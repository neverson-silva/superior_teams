# Auditoria da experiência dos participantes em reunião

Esta matriz registra o estado atual do Superior Teams Desktop, as evidências no
código e o que ainda depende de validação em uma reunião real. A referência
visual é o screenshot fornecido pelo usuário. Os detalhes internos do Teams
original não são tratados como comprovados quando não há evidência direta.

## Matriz de evidências

| Recurso | Implementação atual e evidência | Lacuna ou validação pendente |
|---|---|---|
| Atividade de fala local | `AudioProcessor::analyze_voice_activity` recebe PCM do microfone antes da mistura. O adaptador macOS mede RMS somente do microfone e consulta o processador existente. `MeetingCall` impede destaque quando o microfone local está fechado. Ver `native-media-engine/crates/media-core/src/processing.rs`, `native-media-engine/crates/media-platform/src/adapters/macos/call_audio.rs` e `desktop/src/application/meeting_call.rs`. | Não foi observado durante uma chamada. Se o processador de efeitos não estiver disponível, a aplicação usa RMS de microfone como fallback. |
| Atividade de fala remota | O adaptador WebRTC lê o bit de voz da extensão RFC 6464 negociada; cada pacote é atribuído ao participante pelo `sourceId` de áudio no roster antes da mistura. O mute é resolvido no endpoint do próprio source, não agregado de outro dispositivo. O tracker mantém estado por participante, usa 4 pacotes para ativar e 450 ms para liberar, permitindo sobreposição. Mute verdadeiro e estado desconhecido não produzem destaque. Ver `meeting_rtc.rs`, `meeting_protocol.rs` e `meeting_call.rs`. | A atribuição exige que o identificador RTP do pacote corresponda ao source de áudio no roster; esse vínculo não foi confirmado com amostras por participante nesta sessão sem fala. A extensão também precisa estar negociada. |
| Microfone | O estado local vem do estado efetivo da captura; o remoto vem do roster. `participant_microphone_muted` e `participant_audio_source_muted` usam helpers comuns que aceitam endpoint em objeto ou array, streams no nível do participante e mute por stream/endpoint. Um device aberto não torna elegível áudio residual de outro mutado. A projeção preserva `Unknown`, `Open` e `Muted`, e só mostra mute confirmado. | Mudanças reais de mute/unmute e áudio residual por endpoint não foram observados nesta sessão de validação. |
| Câmera e vídeo | A projeção separa câmera habilitada da recepção de frames. A leitura do estado de câmera reutiliza o mesmo parser de roster para endpoints em objeto ou array e streams no nível do participante; direções explícitas só de recepção não viram câmera ligada. O estado distingue vídeo indisponível, aguardando primeiro frame, recebendo e interrompido; os frames expiram e a UI usa `ObjectFit::Cover`. Os MIDs negociados são mantidos por slot. A fonte só passa a representar frames após sucesso de `applyChannelParameters`; respostas antigas são ignoradas ao mudar o plano de negociação. | A reunião atual está com as câmeras desligadas: não abriu track H.264 nem publicou access unit. O primeiro frame, interrupção e recuperação não puderam ser observados ao vivo. |
| Seleção e associação de vídeo remoto | `remote_video_slots_from_answer` mantém `(MID, streamMsid)` por slot; `RemoteVideoSlots` envia `sourceId` do roster por `applyChannelParameters`/`controlVideoStreaming`. O SSRC RTP permanece separado do `sourceId`; os frames são encaminhados por MID → fonte selecionada → participante. O mapa receiver↔MID é atualizado quando chega `RemoteTrack`, depois de o driver anexar o receiver. A estratégia foi comparada em modo somente leitura com `teams-linux-rs-main`; nenhuma engine nativa Linux/Windows foi alterada. Ver `meeting_sdp.rs`, `meeting_protocol.rs`, `meeting_rtc.rs` e `meeting_call.rs`. | Em execução real, a track Opus resolveu `receiver_id=0` para `MID 0`. Como as câmeras estão desligadas e o roster não publicou fontes de vídeo, a resolução H.264 e a renderização do frame ainda não foram exercitadas. |
| Avatar e fundo | A projeção reutiliza o cache compartilhado de perfis. Fotos são circulares e centralizadas; a paleta é derivada do conteúdo e cacheada pelo hash. A extração aceita `data:` e `file://` apenas no cache do app, com limite de leitura; o fallback usa paleta determinística por participante. Ver `projection_meeting.rs`, `backend_sync.rs`, `avatar_cache.rs` e `meeting_live.rs`. | A captura pós-ajuste mostra fundos distintos e a foto local. A região equivalente do tile local mede `#342C2B`, contra `#3B2E24` no screenshot de referência: a tonalidade quente aparece, mas ainda difere em luminosidade e azul. O outro participante não tem foto no roster e usa a paleta fallback. |
| Qualidade de conexão | Estatísticas de vídeo são associadas por MID à fonte de roster cuja seleção foi confirmada; áudio usa o identificador de origem recebido e seu endpoint. Receiver reports alimentam o tile local. Os tiers continuam desconhecidos sem métricas válidas. Ver `meeting_rtc.rs` e `meeting_call.rs`. | O Teams original mostra barras de conexão no tile local; o Superior não as exibiu nesta sessão sem envio local de mídia. As métricas por fluxo e sua correspondência com a UI ainda precisam de uma sessão com amostras. |
| Identificação e atividade visual | Nome, ícone de mute, barras de conexão condicionais e borda de fala são compostos no tile. A borda usa uma camada absoluta e não altera a geometria. Ver `meeting_live.rs` e `theme.rs`. | A captura confirma avatar e mute. Não houve fala audível nem participante desmutado no Superior; a resposta visual da borda e speakers simultâneos segue sem validação ao vivo. |

## Diferença em relação ao código em `HEAD`

O baseline abaixo é o código versionado consultado nesta auditoria. Ele mostra
que várias capacidades já existiam; as mudanças do worktree refinam as lacunas
indicadas, sem reivindicar a autoria dessas capacidades preexistentes.

| Recurso | Baseline em `HEAD` | Lacuna observada | Solução no worktree atual |
|---|---|---|---|
| Fala local | Já havia VAD no adaptador macOS. | O fallback de atividade usava RMS do pacote final, podendo incluir efeitos ou mistura. | O contrato acrescenta RMS de microfone separado e VAD pelo `AudioProcessor` existente; o estado local também respeita mute efetivo. |
| Fala remota | Já havia RFC 6464, tracker por participante e filtro de mute agregado. | Um participante com dois endpoints podia herdar o estado aberto de um ao avaliar pacotes do endpoint mutado. | Mantém o estado de fala por identidade visual, mas consulta mute por source/endpoint antes de alimentar o tracker; limpa participantes indisponíveis. |
| Microfone | Já havia enum `Unknown/Open/Muted` e projeção do mute. | Semântica de UI já estava modelada; transições reais não tinham evidência nesta auditoria. | Preserva os estados e mantém a regra de não destacar participantes mutados ou desconhecidos. |
| Câmera/vídeo | A apresentação era selecionada pelo booleano `camera_enabled`. | Câmera ligada podia ser confundida com frame pronto; não havia estado explícito para espera/interrupção. | Acrescenta `ParticipantVideoPresentationState` e mostra vídeo apenas enquanto há frame atual. |
| Avatar/fundo | Já havia foto circular, fallback e cor baseada na imagem. | A chave de cache usava endereço do conteúdo; o fallback da imagem podia ficar vazio. | O cache usa hash do conteúdo e o fallback mantém iniciais sem alterar a geometria. |
| Conexão | Estatísticas de fluxos recebidos eram associadas a participantes remotos. | O tile local não recebia métricas pelo mesmo caminho. | Consolida uma leitura de estatísticas e agrega receiver reports de saída para o participante local. |
| Borda de fala | A borda era aplicada diretamente ao tile. | A espessura da borda podia alterar suas dimensões. | A borda é desenhada numa camada absoluta, preservando a geometria. |
| Contrato de áudio | `VoicePacket` só expunha RMS geral; `AudioProcessor` não oferecia atividade de fala. | O consumidor não conseguia distinguir nível do microfone do nível pós-processamento. | Adiciona `microphone_rms` e um método default de análise ao contrato compartilhado; somente o adaptador macOS foi ligado nesta etapa. |
| Formas do roster de mídia | O parser de câmera da projeção aceitava somente `endpoints` como objeto. | Estados de câmera podiam ficar desconhecidos para endpoint em array ou streams no participante; a seleção de fontes já aceitava essas formas. | Centraliza leitura de endpoints, streams e direção em `meeting_protocol` e reutiliza o helper na projeção GPUI. |

## Contratos e plataformas

O contrato compartilhado de áudio define `microphone_rms` opcional no pacote de
voz e um método default `AudioProcessor::analyze_voice_activity`, preservando
uma implementação neutra para plataformas que ainda não fornecem VAD. Nesta
etapa, a captura/VAD foi ligada somente ao adaptador macOS. Não foram alterados
adaptadores nativos Linux ou Windows.

Os crates compartilhados `media-core` e `media-application` passaram em
`cargo check` para `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc` e
`x86_64-pc-windows-gnu`. Isso valida os contratos compiláveis, não a execução
de mídia nesses sistemas.

Como referência somente leitura, `vendor/teams-linux-rs-main/crates/teams-av/src/engine.rs`
expõe estatísticas RTP agregadas de entrada e saída. Não foi encontrada ali
uma fonte de active-speaker individual que substitua os metadados de áudio
associados a cada fluxo. A recepção de vídeo reserva nove slots de galeria e
associa `source_stream_id` à posição de recepção; o GPUI agora mantém nove
slots `recvonly` com MIDs separados e associa cada fonte selecionada ao
participante pelo roster. A estrutura é compatível com esse contrato, mas a
execução atual não recebeu H.264 para confirmar frames.

## Evidência estática do Teams original e referência Linux

Foi feita uma inspeção somente leitura de `/Applications/Microsoft Teams.app`
com REA. A varredura examinou 1.594 entradas, mas só sondou 47 arquivos e leu
3.548 bytes; não identificou candidatos de runtime. Os links simbólicos não
foram seguidos, e bytes não lidos permanecem desconhecidos. Portanto, essa
varredura de diretório não prova ausência de componentes nem descreve
comportamento em execução (Evidence `ev_487a18d38a9076c37d61ba1edfe1de99506be15f38af40d9a96aa7c0112065ca`).

Uma análise estática separada, sem executar o cliente, leu os bundles
inventariados `client-bindings/scwv2_bundle.js`,
`client-bindings/calling_electron_bundle.js` e
`client-bindings/rt_js_bindings_bundle.js`. Neles foi observado que o cliente
registra `SlimCorePIE.CallHandlerOnActiveSpeakerListChanged` e
`CallHandlerOnDominantSpeakerListChanged` como eventos distintos. O handler de
active speakers atribui a lista `activeSpeakers` ao `voiceLevel` de cada
participante; a lista dominante atualiza separadamente `dominantSpeakerInfo`.
Também há a propriedade SlimCore `ParticipantIsActiveSpeaker` ligada ao
`voiceLevel`. Isso confirma que o cliente original distingue atividade
individual de ordenação/seleção de speaker dominante no caminho SlimCore; não
confirma que a borda do screenshot é acionada exclusivamente por esse campo.

A análise dos bundles foi parcial: três arquivos JavaScript foram analisados,
78 arquivos do pacote ficaram fora da seleção e o grafo registrou relações
dinâmicas/ambíguas desconhecidas. O código observado é estático e não estabelece
que esses handlers foram usados pela sessão capturada (Evidence pai
`ev_ac03d3929628af482f0e5b4b36d239909965b1673e5cdecf9ff2a13aa84d651e`). Como
o Superior não possui um adaptador SlimCore/PIE, sua implementação usa a
extensão de nível de áudio por fluxo RTP que já chega ao adaptador WebRTC,
aplicando a identificação e o mute do endpoint do roster antes do tracker por
participante. Para o participante local, usa o VAD e o nível do microfone já
presentes no pipeline de áudio macOS. Não foi criado um segundo pipeline de
captura.

Na referência somente leitura `vendor/teams-linux-rs-main`, o código de
`teams-av` confirma o contrato de seleção de vídeo por pares `(MID,
source_stream_id)` e expõe estatísticas de entrada/saída. Busca literal no
escopo de crates de mídia por active speaker, dominant speaker e voice activity
não encontrou um contrato individual equivalente. Esse resultado da busca não
é prova de ausência em caminhos dinâmicos ou dependências externas. Nenhum
arquivo dessa referência foi alterado.

## Verificações executadas

- `cargo check --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop`: passou no macOS.
- `cargo test --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop participant_ -- --nocapture` passou 28 testes cobrindo atividade de fala, mute por endpoint, associação de áudio/vídeo, slots de vídeo, projeção da câmera, paleta/cache de avatar e parser do roster. Para contornar somente durante a compilação um import ausente no módulo preexistente `window_chrome_policy.rs`, o import foi inserido temporariamente e os bytes originais do arquivo foram restaurados ao fim; nenhuma alteração desse módulo foi mantida.
- `cargo test --manifest-path crates/native-media-engine/tests/Cargo.toml --test audio_contracts`: 15 testes passaram, incluindo compatibilidade do hook VAD opcional.
- `cargo test --manifest-path crates/native-media-effects/Cargo.toml --test voice_activity_tests`: 1 teste passou para o detector VAD no adaptador macOS.
- `cargo build --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop`: passou após a correção do gatilho de reprojeção e suporte a `file://`.
- `rustfmt --edition 2024 --check` nos arquivos Rust alterados e `git diff --check`: passaram.
- Após corrigir o refresh do mapa receiver↔MID, o binário recompilado conectou ICE/DTLS e registrou `RTCRtpReceiverId(0) -> MID 0` para a track Opus. A reunião não forneceu track H.264.
- O `cargo build` mais recente passou depois do ajuste de tonalidade dos tiles. `rustfmt --check` e `git diff --check` também passaram.
- Na revisão posterior, `cargo check` e `cargo build` do binário GPUI passaram no macOS, e os contratos `superiorteams-media-core`/`superiorteams-media-application` passaram em Linux GNU, Windows GNU e Windows MSVC.
- `audio_contracts` passou novamente (15 testes) e `voice_activity_tests` passou novamente (1 teste).
- Sem o contorno temporário descrito acima, o comando GPUI continua falhando antes dos testes em `window_chrome_policy.rs:125`, que usa `MEETING_TITLEBAR_HEIGHT_POINTS` sem import. O arquivo permaneceu com os bytes preexistentes após a execução; a falha de compilação direta continua fora deste escopo.
- `rustfmt --edition 2024 --check` nos arquivos Rust desta revisão e `git diff --check` passaram.

Essas verificações não substituem a captura e comparação visual da reunião real descritas abaixo.

## Capturas iniciais pós-recompilação

Este registro descreve as capturas anteriores ao ajuste final da paleta, que
está documentado na validação mais recente ao fim deste arquivo.

Em 2026-12-12, após recompilar e reiniciar o Superior Teams para validar as
correções em execução, foram capturadas as janelas pelo ScreenCaptureKit, em
escala 1:

- Screenshot de referência do Teams original fornecido pelo usuário: 1200 × 766,
  `/Users/neverson/Library/Application Support/orca/agent-session-attachments/eb0a432e-c86e-4a03-894a-c6f1ae1e2afe/orca-paste-1797085773807-899e5966-bf20-475f-8c6c-023f34fc4d65.png`.
- Teams original ao vivo: 1492 × 862,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/d04ab06f-517b-4a96-ad6a-9fb1b837264a-screenshot.png`.
- Teams original após o reinício do Superior: 3076 × 1816,
  `/tmp/teams-original-active-after-superior-restart.png`. A árvore de
  acessibilidade confirma 2 participantes, ambos silenciados, e o controle da
  câmera em estado desligado.
- Superior Teams recompilado antes da correção do `file://`: 1180 × 780,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/15965afc-3e7e-4c94-80dc-0b7332fc9322-screenshot.png`.
- Superior Teams após a correção e reingresso: 1180 × 780,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/d96cbe67-aac9-42ba-a0bb-9bb6c7d5e97d-screenshot.png`.

As capturas finais mostram dois participantes no Superior: “teste original”
com iniciais e Neverson com foto circular e mute local confirmado. Ambos estão
sem vídeo recebido nessa sessão. O screenshot da referência mostra o mesmo
avatar local no tile quente e outro participante com tile teal e borda roxa.

A primeira captura pós-reinício ainda mostrou o fallback: na mesma posição
relativa do tile local, a amostra foi `#1C3136`. A investigação encontrou duas
causas: a foto autenticada não acionava nova projeção quando apenas ela mudava,
e a foto persistida pelo adaptador Graph chegava como URL `file://`, formato que
a extração de cor não decodificava. O sincronizador agora reprojeta os
participantes quando a foto autenticada muda. A leitura de imagem em disco é
limitada a arquivos canônicos dentro do diretório de cache de avatares do app,
e a chave do cache de paleta usa o conteúdo da imagem.

Na captura anterior ao ajuste de intensidade do tint, comparando a mesma posição
relativa do tile local, o ponto
da referência em `(40, 120)` é `#3C2E24`; o ponto correspondente no Superior
em `(643, 143)` é `#2E221D`. A média da pequena região de fundo foi `#3B2F23`
na referência e `#2E221C` no Superior. A correção removeu o fallback teal e
produziu a paleta quente individualizada; ainda há diferença de luminosidade
e saturação em relação à referência. Não foi possível validar o algoritmo
proprietário do Teams; a paleta derivada da foto é uma aproximação explícita.

As capturas não têm a mesma disposição nem o mesmo número de pessoas da
referência de três participantes, portanto a diferença pixel a pixel da tela
inteira não é válida. A comparação por região valida avatar circular, fallback
de iniciais, fundo individual e mute local. Atividade de fala, mute remoto,
speakers simultâneos, primeiro frame de vídeo, interrupção/recuperação e
qualidade da conexão permanecem sem evidência ao vivo: a reunião disponibilizada
está sem fala audível e sem vídeo recebido no Superior.

## Validação visual e de runtime mais recente

Em 2026-12-12, o usuário liberou novamente o chaveiro `login` para o novo
binário. O Superior entrou na reunião em modo sem áudio, sem microfone e sem
câmera. O trace registra ICE/DTLS conectados, 21 pacotes recebidos e somente
uma track Opus. No evento de abertura, o mapeamento agora resolveu
`RTCRtpReceiverId(0) -> MID 0`, confirmando a atualização do mapa depois de o
driver anexar o receiver. Nenhuma track H.264, access unit ou fonte de vídeo foi
observada; `meeting_video_roster_sources` reportou `source_count=0`.

Capturas em escala 2, feitas às 20:28 de 2026-12-12 sem interação com
controles de mídia:

- Teams original: 3076 × 1816, `/tmp/teams-original-validation.png`.
- Superior Teams recompilado: 2584 × 1784,
  `/tmp/superior-participants-validation.png`.
- Screenshot de referência fornecido pelo usuário: 1200 × 766, indicado acima.

O Teams original mostra `teste original` no palco principal com iniciais e
microfone silenciado, enquanto Neverson aparece na prévia própria com foto,
barras de conexão e microfone aberto. A câmera está desligada. No Superior, as
mesmas identidades aparecem em dois tiles iguais; Neverson usa foto circular, e
os dois tiles indicam mute, consistente com a sessão ingressada sem áudio.
Assim, as capturas confirmam estados visuais de avatar, fallback, mute e
indicador de conexão no Teams original, mas os estados de mídia e a composição
não são equivalentes entre clientes. A diferença de layout também impede
comparação pixel a pixel da tela inteira.

Para comparar o fundo, foi amostrada a mesma região normalizada do tile local na
referência e no Superior. A média de uma janela de 11 × 11 pixels foi
`#3B2E24` na referência e `#342C2B` no Superior (diferença RGB `+7, +2, -7`).
O Superior agora mostra fundos claramente individualizados; o tile sem foto usa
fallback roxo, e o tile local tem tom quente. Permanecem diferenças de
saturação e azul; o algoritmo do cliente original não foi confirmado. A
intensidade do tint foi ajustada para 30%/16% no tema escuro, 9%/4,5% no claro
e zero em alto contraste.
O diâmetro do avatar local é de cerca de 184 pontos no Superior, próximo aos
cerca de 160 px do screenshot de referência após normalizar a escala.

O Superior não exibiu barras de conexão nesta sessão; seus dados de qualidade
ficaram desconhecidos e o indicador permaneceu oculto. Não houve fala audível
nem track de vídeo H.264, então a borda de active speaker, a renderização do
primeiro frame, interrupção e recuperação continuam sem prova visual ao vivo.
Isso não indica falha no decoder: nenhum fluxo de vídeo foi oferecido nesta
execução. Os controles de mídia não foram acionados durante a validação.

O trace `SUPERIOR_MEETING_TRACE=1` foi mantido sem nomes, URLs, tokens ou SSRCs
em claro. A validação foi feita no macOS. Os adaptadores nativos Linux e Windows
não foram alterados; os contratos compartilhados continuam neutros por
plataforma.

Após a compilação final, reiniciei o Superior e reingressei na mesma reunião
pelo banner de chamada remota, sem novo prompt do Chaves. A árvore e a captura
confirmam a janela de reunião aberta no binário recém-compilado; os ícones de
microfone e câmera estão desligados. As capturas de comparação atuais são:

- Teams original: 1280 × 739 pixels na escala 0,858, janela de 1492 × 862
  pontos, `/tmp/teams-original-validation-final.png`.
- Superior Teams recompilado: 1512 × 882 pixels na escala 1,
  `/tmp/superior-participants-validation-final.png`.

O Teams original mostra `teste original` no palco e a prévia própria de
Neverson; o Superior mostra as duas identidades em tiles de mesmo tamanho. O
participante remoto está silenciado nos dois clientes; o microfone local aparece
aberto no Teams e silenciado no Superior. As câmeras estão desligadas, sem
frames remotos. Essa diferença de layout impede uma comparação pixel a pixel
equivalente nesta sessão. A captura confirma avatar circular local, fallback
por iniciais, identificação e ícones de mute no Superior; não há fala nem vídeo
para validar a borda de atividade, transição para vídeo ou recuperação de track.

O `cargo check` e o `cargo build` do binário GPUI passaram no macOS após corrigir
a conversão de `RtpCodecKind` para o campo textual usado nas estatísticas de
fluxo. Os contratos compartilhados passaram novamente em
`x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu` e
`x86_64-pc-windows-msvc`. `audio_contracts` passou 15/15 e
`voice_activity_tests` passou 1/1. O teste seletivo do binário GPUI continua sem
executar: a compilação de testes falha em
`ui/windowing/window_chrome_policy.rs:125` porque
`MEETING_TITLEBAR_HEIGHT_POINTS` não está importado nesse módulo preexistente;
ele foi preservado sem alterações nesta revisão.
