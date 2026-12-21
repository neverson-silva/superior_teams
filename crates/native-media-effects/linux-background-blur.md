# Auditoria do pipeline de segmentação e fundo no Linux

## Fluxo que foi auditado

1. V4L2/MJPEG entrega o quadro ao `camera_capture_hub`. A distribuição usa filas limitadas que privilegiam o quadro mais recente.
2. Na pré-chamada, `CameraPreviewCapture` obtém pixels acessíveis à CPU, preserva sequência e timestamp, aplica o processador de vídeo e entrega o resultado ao GPUI.
3. Na chamada, `LocalVideoWorker` instala o processador no encoder. O encoder processa o quadro uma vez e usa a mesma saída para codificação e `latest_processed_frame`. O preview local em chamada exige a sequência correspondente. O H.264 processado segue pelo transporte da chamada.
4. `VideoPipelineOrchestrator` escolhe a máscara uma vez e entrega a mesma ao compositor. Blur e substituição usam essa porta compartilhada. O backend da inferência é selecionado separadamente do compositor.
5. Compositor GPU aceita quadros RGB/BGRA diretamente e os formatos de câmera YUYV/NV12 via conversão. Esses últimos passam por conversão para RGBA e retorno ao formato original; há quantização de crominância nessa fronteira.

O preview da pré-chamada e o quadro enviado pelo encoder usam o mesmo processador. O preview local pode pular quadros para limitar trabalho. O teste de codificação local descrito abaixo não abre RTP nem envia vídeo a outra pessoa.

## Causa raiz reproduzida

O erro estava antes da inferência. `FrameInputPreprocessor` preenchia o tensor quadrado com *letterbox* e removia o padding ao ampliar a máscara. O grafo oficial do MediaPipe define `keep_aspect_ratio: false`: ele redimensiona a imagem inteira para cada tensor. Para o modelo quadrado, portanto, o quadro completo é esticado para 256×256, e a saída inteira é ampliada de volta ao quadro. O padding e o corte introduziam deslocamento e deformação da silhueta. A camiseta e o tronco recebiam valores de fundo, permitindo que blur ou cenário virtual atravessassem o corpo.

CPU, WGPU e OpenVINO compartilhavam o mesmo pré-processador incorreto. A paridade CPU/GPU anterior provava que os backends calculavam a mesma coisa, mas não que a geometria correspondia ao modelo. Não era necessário substituir o modelo para corrigir esta falha.

## Correções aplicadas

- CPU/Tract, WGPU e OpenVINO agora esticam todo o quadro à dimensão exata do modelo e ampliam toda a máscara. O modelo quadrado também é usado pelos candidatos automáticos Linux WGPU e OpenVINO para manter a geometria constante.
- A saída ONNX já inclui sigmoid. `calibrated_mask` agora aceita somente probabilidades finitas em `[0,1]`, sem segunda ativação ou deslocamento artificial; saída inválida provoca erro e permite tentar o próximo backend.
- A máscara é validada contra o timestamp do quadro. Blur sempre infere o quadro corrente e não aplica EMA. A substituição continua podendo usar cache por timestamp e suavização adaptativa, mas reduz o peso temporal quando há mudança rápida por pixel.
- CPU e WGPU fazem upsampling bilinear, refinamento bilateral guiado por RGB apenas na máscara e blur de fundo com exclusão de amostras que contenham cobertura de pessoa. O primeiro plano continua vindo do quadro de câmera. A composição mistura primeiro plano e fundo processado uma vez com alpha de cobertura.
- O compositor WGPU usa um único Gaussian separável com a dispersão combinada dos passes anteriores, sem o segundo passe espaçado que deixava o fundo com manchas. O fallback CPU usa três passes de caixa para aproximar a mesma curva.
- No blur, probabilidades de pessoa ambíguas são convertidas com uma rampa mais conservadora para preservar mãos e outras regiões de primeiro plano pouco confiantes. A máscara de substituição e mattes alpha mantêm suas curvas próprias.
- A escolha do backend de composição permanece independente da inferência. Linux tenta NPU OpenVINO, GPU WGPU e CPU Tract, aceitando um candidato somente depois da inicialização e inferência de aquecimento. Não há ONNX Runtime nem seleção de Execution Providers neste crate.
- Em builds de desenvolvimento, `SUPERIOR_BLUR_DISABLE_JOINT_BILATERAL=1` permite comparar o upsampling cru com o refinamento de máscara. `SUPERIOR_BLUR_DISABLE_TEMPORAL_MASK=1` remove a EMA da substituição. Em release, essas chaves não alteram o comportamento.

## Modelo e alternativas

O modelo atual é o MediaPipe Selfie Segmenter convertido para ONNX. Ele recebe RGB `float32` em `[0,1]` no layout NCHW, com dimensões 256×256 ou 256×144, e devolve uma probabilidade por pixel. É uma segmentação de pessoa, não um matte especializado para cabelos. O cartão do modelo o direciona a pessoas proeminentes em experiências interativas, incluindo videoconferência, e documenta queda de qualidade com pouca luz, ruído, movimento rápido e grandes oclusões; dedos podem faltar. O conjunto completo de treinamento não está publicado. Detalhes e alternativas comparadas estão em [models/README.md](models/README.md).

MODNet e PP-Matting oferecem saída alpha de matting; RVM acrescenta estado recorrente para coerência temporal. Nenhuma alternativa foi treinada ou executada nestes quadros, portanto não há evidência local para preferi-la. RVM também é GPL-3.0. A avaliação não substitui validação de licença dos pesos de terceiros.

## Aceleração encontrada neste host

Na validação Linux x86_64, WGPU escolheu a NVIDIA GeForce MX450 via Vulkan para inferência e composição; Tract executou a referência CPU. A descoberta de NPU não resultou em backend operacional: OpenVINO falhou ao carregar `openvino_c`, e não há dispositivo `/dev/accel`. Portanto, este host comprova WGPU e CPU, mas não comprova NPU. Inferência WGPU faz upload do tensor e readback da máscara; composição GPU lê pixels e retorna quadro acessível à CPU. Não foi verificado compartilhamento zero-copy.

## Reprodução e inspeção

O replay opt-in aceita PNGs numerados em um diretório privado definido por `SUPERIOR_BLUR_REPLAY`. Ele grava, para cada modelo e compositor disponível, a fonte, entrada de modelo, probabilidade bruta, máscara refinada, overlay, fundo processado, primeiro plano e saída. O caminho do orquestrador também grava a máscara bruta, a máscara após estabilização temporal e a saída de substituição. O mesmo replay produz a composição com um padrão virtual de teste.

```sh
cd crates/native-media-effects
export SUPERIOR_BLUR_REPLAY=/caminho/privado/para/quadros
cargo test --test blur_replay replay -- --ignored --nocapture
SUPERIOR_BLUR_TRACE=1 cargo test --test blur_replay local_h264_roundtrip -- --ignored --nocapture
```

Os comandos exigem build de desenvolvimento e podem sobrescrever PNGs de diagnóstico no diretório informado. Os arquivos incluem imagem da câmera; mantenha o diretório privado. `SUPERIOR_BLUR_TRACE=1` registra backend, adaptador, timestamps, idade da máscara, transferências e tempos, com sincronizações extras que alteram a latência medida.

## Evidência de 20/12/2026

O replay reproduzível utilizou três recortes dos prints e duas imagens de webcam salvas anteriormente (640×480 e 1280×720). Uma dessas imagens já continha blur aplicado antes do replay; ela mede se o novo efeito preserva a entrada, mas não permite recuperar detalhes que já não existiam.

No quadro 1280×720, foram selecionados manualmente retângulos sobre regiões aproximadas, sem máscara de referência rotulada. A fração de pixels com alpha `>=240/255` mudou assim entre o resultado antigo e o resultado após correção, usando a saída do modelo quadrado:

| Região amostrada | Antes | Depois |
| --- | ---: | ---: |
| Rosto | 77,7% | 95,1% |
| Braço | 43,5% | 59,6% |
| Camiseta | 4,7% | 70,8% |
| Tronco | 4,5% | 100% |
| Mão | 20,8% | 65,4% |

O modelo landscape elevou camiseta para 71,7% e tronco para 100%; braço ficou em 58,0% e mão em 50,2%. Esses números são medidas de opacidade em caixas aproximadas, não IoU, Dice ou verdade-terreno. O artefato visual [antes e depois da substituição](/tmp/superior-rootcause-replay-20261219/replacement-before-after.png) mostra o padrão virtual atravessando a camiseta no caso antigo e a região opaca no caso corrigido. O quadro de origem continua com a nitidez que já possuía.

Para verificar preservação, a composição foi comparada à fonte nos mesmos retângulos. O erro absoluto médio por canal, em níveis de 8 bits, caiu de 37,3 para 1,8 na camiseta, de 32,8 para 0 no tronco, e de 5,2 para 0,3 no rosto. CPU e GPU produziram resultados equivalentes para essa comparação.

Cinco quadros foram executados em Tract e WGPU, e as máscaras quadradas diferiram no máximo `1/255`. O teste `local_h264_roundtrip` executou blur e substituição separadamente pelo processador do encoder e recebeu 30/30 quadros para cada efeito. Em blur, o preview do encoder coincidiu com a saída submetida e o erro RGB médio após decodificação foi 1,309/255. Na substituição, o erro médio foi 7,167/255. As iterações após a primeira variaram de 35 a 87 ms; este caminho de teste não comprova 30 fps e não mede RTP nem recepção remota.

## Limitações que permanecem

### Refinamento de alpha na substituição de fundo

A referência local `teams-linux-rs-main` usa uma transição de confiança entre 0,26 e 0,74. A referência `rusty-teams-main` limita a contribuição do filtro guiado de acordo com a probabilidade original da máscara. Os compositores CPU e WGSL do Superior passaram a usar esses dois princípios. Na curva anterior, uma probabilidade de 0,5 produzia alpha de aproximadamente 0,69. Agora ela produz 0,5 em uma região uniforme. O desktop Linux usa a máscara do quadro atual para a substituição de fundo, sem misturar a máscara anterior.

O replay local comparou os mesmos cinco quadros com a mesma saída bruta do MediaPipe e a mesma GPU, uma GeForce MX450 via Vulkan. A fração de pixels com alpha intermediário caiu de 5,23% para 4,73%. Essa medida descreve a mudança na opacidade, sem uma máscara de referência rotulada. Os sete testes de vídeo passaram. A codificação e decodificação local H.264 processou 30 quadros de blur e 30 de substituição. A comparação visual ainda mostra regiões do fundo real preservadas quando o modelo as identifica como primeiro plano. [Comparação antes e depois](/tmp/superior-matte-replay.oqJmkI/comparacao-substituicao.png)

O MODNet 320×192 incluído no Rusty Teams foi avaliado separadamente com ONNX Runtime em CPU e quatro threads. Após o primeiro quadro, mediu 46 a 70 ms por inferência nesse ensaio, com compilação concorrente na máquina. Em uma entrada com blur prévio, retirou mais pixels do ambiente. Em uma foto de 640×480, deixou o fundo atravessar parte da camiseta. Essa troca não entrou no pipeline. [Comparação MediaPipe e MODNet](/tmp/superior-matte-replay.oqJmkI/comparacao-modnet.png)

A Iriun entregou 12 quadros de 1280×720 com a pessoa em cena. No quadro analisado, a fração de alpha intermediário caiu de 3,50% para 2,55%. O valor anterior foi calculado com a fórmula antiga sobre o mesmo tensor. A reprodução da fórmula atual coincidiu com o alpha produzido pelo wgpu a até um nível em 8 bits. O braço e o rosto ficaram definidos, mas parte da camiseta continuou classificada como fundo na máscara bruta. O MODNet recuperou parte dessa camiseta, enquanto o MediaPipe landscape recortou também parte do braço neste quadro. A troca global de modelo segue sem validação suficiente. [Captura, composição Vulkan e máscaras](/tmp/superior-matte-iriun-verification.YBlatz/comparacao-iriun.png)

### Comparação com modelos de matting externos

Os testes usaram ONNX Runtime em CPU com quatro threads, sem alterar o pipeline do aplicativo. A mediana de inferência exclui a primeira execução e o tempo de captura, conversão e composição. A opacidade foi medida em um retângulo selecionado manualmente sobre a camiseta no mesmo quadro da Iriun, com alpha de pelo menos 245/255. O modelo MediaPipe atual teve 0% de pixels opacos nesse retângulo. Os quatro modelos preservaram o rosto e removeram a parede nos outros dois retângulos amostrados. Esse recorte não mede qualidade global.

| Modelo | Mediana de inferência | Camiseta opaca | Resultado visual |
| --- | ---: | ---: | --- |
| RVM MobileNetV3 | 28,7 ms a 640×360 e 46,4 ms a 1280×720 | 0% a 1280×720 | Manteve a silhueta da camiseta parcialmente transparente. [Comparação](/tmp/superior-rvm-eval.VOj7zN/comparacao.png) |
| PP-MattingV2 | 44,5 a 48,9 ms a 512×288 | 100% | Recuperou o tecido amostrado. Abriu buracos em outra referência. [Comparação](/tmp/superior-rvm-eval.VOj7zN/comparacao-pp.png) |
| BiRefNet Lite Matting | 1,49 a 1,54 s a 512×512 | 100% | Preservou melhor o tecido na Iriun, ainda manteve pixels da almofada. [Comparação](/tmp/superior-rvm-eval.VOj7zN/comparacao-birefnet.png) |

O ensaio usou o [RVM oficial](https://github.com/PeterL1n/RobustVideoMatting), a [exportação ONNX do PP-MattingV2](https://github.com/yakhyo/ppmatting) e a [exportação de 512 do BiRefNet Lite Matting](https://huggingface.co/FixedSeed/lattice-vision). O BiRefNet fica como referência de qualidade offline. Para uma variante de tempo real, o PP-MattingV2 ainda precisa comprovar paridade em movimento e tempo de inferência em GPU ou NPU. O [PP-HumanSegV2-Lite do PaddleSeg](https://github.com/PaddlePaddle/PaddleSeg/blob/release/2.10/contrib/PP-HumanSeg/README.md) é outro candidato por ter sido desenhado para segmentação de pessoas em teleconferência.

- A captura V4L2 direta posterior gerou dez quadros quase pretos tanto em YUYV quanto em MJPEG. Eles não contêm uma pessoa útil para validar movimento. As imagens de webcam salvas anteriormente foram reutilizadas; não há sequência válida de mãos e cabeça em movimento capturada após a correção.
- Não existe NPU operacional neste host; não houve teste de paridade NPU.
- A volta H.264 local valida o caminho do encoder e preview local, não uma chamada real, RTP, recepção remota ou a janela GPUI em execução.
- Não há ground truth rotulado para IoU, Dice, boundary F-score ou erro de alpha. Baixa luz, contraluz, cabelo complexo e latência temporal em movimento rápido não foram avaliados de forma controlada.
- O replay permite inspecionar cada imagem exportada, mas não fornece um painel GPUI ao vivo.
- A imagem de entrada usada no H.264 de substituição já tinha blur. Nela, o padrão virtual ainda aparece parcialmente sobre uma faixa da camiseta próxima à borda direita. A máscara bruta nessa faixa contém probabilidades intermediárias; o replay não permite separar uma falha do modelo de uma ambiguidade criada pelo blur presente na fonte. A correção de geometria está comprovada, mas a aceitação visual completa da máscara permanece aberta até validar quadros originais nítidos.

## Ensaio nativo de câmera e encoder Linux — 20/12/2026

O teste opt-in `linux_camera_blur_pipeline_and_h264_receive_path` usa `NativeMediaEngine` para enumerar e capturar V4L2, instala um `VideoPipelineOrchestrator` no `LinuxRealtimeEncoder`, lê `latest_processed_frame` (o mesmo quadro submetido ao encoder) e decodifica localmente os pacotes H.264. A chamada Linux do desktop também instala `create_video_pipeline()` no encoder e usa `latest_processed_frame` para o preview local; portanto, o processamento auditado ocorre no caminho de envio da reunião, além do preview.

Se houver mais de uma câmera, `SUPERIOR_SEGMENTATION_CAMERA_ID` escolhe o ID exato impresso na lista de candidatos. `SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR` define o diretório privado das capturas do teste; em debug, a mesma flag habilita os intermediários DEV-only.

Neste ambiente de execução, a única câmera encontrada foi `VMware Virtual USB Video Device`, 640×480. Os quadros capturados estão quase totalmente pretos, sem pessoa visível. O teste processou 30 quadros e decodificou 30/30. No build release, com fallback OpenH264 por software e sem adaptador WGPU/OpenVINO/NPU disponível, o tempo síncrono de `encode()` (efeitos + H.264) teve mediana de 13,2 ms e p95 de 15,7 ms. O erro RGB médio do primeiro quadro H.264 decodificado frente ao quadro exato do encoder foi 0,222/255. Isso comprova o fluxo e a latência neste fallback; não avalia cabelo, mão, ombro ou movimento porque a câmera não mostrou uma pessoa.

O build debug gravou os estágios intermediários em um diretório privado, e `timings.csv` separava inferência, refinamento, blur e composição. A instrumentação também grava `encoder-timings.csv` com sequência, timestamp, duração síncrona de `encode()`, tamanho do quadro submetido e vazão equivalente. As pastas de `/tmp` daquela execução foram removidas quando o Orca reiniciou; os valores acima foram preservados aqui, mas os PNGs temporários não estão mais disponíveis.

O refinamento CPU passou de uma vizinhança 7×7 para 5×5, reutiliza uma tabela de pesos de cor e pula interiores de alta confiança e áreas externas sem suporte próximo. No build debug do mesmo host, a etapa espacial caiu de cerca de 0,82 s para 0,08–0,12 s por quadro; o resultado de produção deve ser lido pelo ensaio release acima, não pelo perfil debug. A unidade de teste da camiseta continua verificando que uma pequena região de baixa confiança pode ser recuperada por evidência local sem expansão global.

O ensaio não abre RTP nem uma reunião real, e o host atual não expõe uma GPU de inferência utilizável. Para aceitar visualmente o ajuste no Linux, ainda é preciso repetir a captura com uma câmera que mostre a pessoa e movimentos de cabeça, mão e ombro. Até existir essa sequência utilizável, não há comparação visual válida antes/depois nem métrica de borda contra referência anotada neste host.
