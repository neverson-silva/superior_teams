# Roadmap — da documentação à integração futura

**Status:** plano de execução ativo. A documentação está criada e a fundação standalone começou; não há integração com o app.

## Princípios de execução

- Construir a engine primeiro como produto standalone dentro do repositório, em workspace Cargo próprio.
- Usar o app Tauri atual e seus fontes como referência funcional e de interoperabilidade, sem dependê-los no build da engine.
- Avançar e executar no Mac disponível. A arquitetura mantém fronteiras independentes para cada SO, mas a prioridade de implementação atual é exclusivamente macOS; trabalho de adapter Linux/Windows fica adiado.
- Não declarar uma plataforma validada por cross-compilation ou mock. Registrar separadamente compilação, teste simulado, teste de API, teste com dispositivo real e teste manual.
- Não integrar à chamada Teams até a engine isolada cumprir seus gates de saída e o contrato de interoperabilidade ser comprovado.

## Fases

| Fase | Entrega | Validação | Gate de saída |
|---|---|---|---|
| 0. Documentação e decisões | Arquitetura, matriz por SO, detecção de capacidades, renderização, performance, testes, limites e decisões. | Revisão estática concluída; manter documentos sincronizados com implementação. | Escopo standalone, dependências proibidas, interfaces e evidências de sucesso estão explícitos. |
| 1. Workspace e laboratório | Workspace independente, core, relatório e CLI criados. No Mac, Metal/AVFoundation/CoreAudio têm inventários nativos; AVFoundation importa e processa frames ao vivo em Metal, HAL captura microfone com buffer limitado e ScreenCaptureKit inicia captura explícita de display. Há adapters Linux preexistentes documentados; não foram alterados nesta fatia. | Na validação atual do Mac: 120 testes passaram, nenhum falhou e 9 de hardware/permissão ficaram ignorados; Clippy (`-D warnings`) e rustfmt passaram. A sessão software H.264 do VideoToolbox também foi criada e encerrada sem captura. O teste físico opt-in camera→Metal processou três frames simultâneos e confirmou backpressure. O comando de laboratório processou 47 frames 1920×1080 sem descarte nem frame pendente no encerramento. `camera-preview` apresentou 271 frames reais em janela AppKit durante 10 segundos. `metal-self-test` confirmou preto/branco com readback diagnóstico de 8 bytes. A captura física de microfone passou com 187 blocos em 2 s a 48 kHz mono e zero falhas; ScreenCaptureKit→Metal processou 56 frames NV12 1512×982 em 2 s até texturas BGRA privadas, com zero rejeição e sem readback. | O lab é independente de Tauri/WebView, Graph, login e reunião. A implementação desta fatia está concentrada no macOS; fronteiras multiplataforma existentes foram preservadas. |
| 2. Áudio macOS | Inventário de entrada/saída e captura de microfone HAL com callback em tempo real, pool pré-alocado, fila limitada e stop ordenado. | Testes externos de configuração/inventário; captura física opt-in passou no Mac com 187 blocos em 2 s, sem falhas de renderização. | Captura autorizada entrega blocos com formato, timestamp e sequência; falhas e backpressure são observáveis. Playback, loopback e hotplug ficam em fatias futuras. |
| 3. Vídeo local no Mac | Captura AVFoundation, pedido assíncrono de permissão, importação de `CVPixelBuffer` para Metal, compute NV12→BGRA limitado e apresentação direta em drawable `CAMetalLayer` no `camera-preview`. ScreenCaptureKit inicia captura de display por índice. | `camera-capture --metal-process`: 47 frames reais processados sem descarte/backpressure. `camera-preview`: 273 callbacks, 271 frames apresentados/concluídos em 10 segundos, sem descarte/backpressure. Teste opt-in confirmou três frames Metal simultâneos e recusa do quarto. `screen-capture --metal-process` e o teste físico opt-in já validaram importação e compute Metal de frames ScreenCaptureKit; seguem pendentes captura de janela, picker, áudio do sistema, metadata de cor/HDR e validação HiDPI. | Próximos passos no Mac: validar HiDPI, resize/troca de monitor, lifecycle após revogação de permissão, metadata de cor/HDR e medições. Áudio de sistema continua em fatia própria. |
| 4. Codecs e pipeline local | Encode/decode VideoToolbox quando suportado; pipeline sintético/loopback sem Teams. | Contratos externos de configuração/fila e parameter sets AVC/HEVC passaram; uma sessão software H.264 criou, preparou, flushou e invalidou sem abrir captura. O teste opt-in câmera→VideoToolbox foi executado e ampliado para encode→decode: um frame H.264 e um HEVC Main foram codificados e decodificados em `CVPixelBuffer` nativo, importados em Metal, com 619 e 25.764 bytes copiados, zero erro de callback e aceleração de hardware confirmada em ambos. | No Mac: testar formatos de origem variados; evoluir playback/loopback contínuo com limites e métricas; depois medir desempenho, consumo e renegociação. Não integrar à aplicação nesta fase. |
| 5. Backends Windows e Linux | Implementação por APIs nativas descritas na matriz, incluindo capability discovery e fallback por recurso. Linux tem probes, política de rota Portal/X11, stream Portal/PipeWire com contagem de tipos SPA sem mmap e captura V4L2 single-planar MMAP para frames CPU. DMA-BUF/GPU, V4L2 multi-planar, PipeWire camera source e captura direta X11 seguem pendentes. Windows segue sem adapter nativo. | CI/cross-checks comuns e mocks executáveis no Mac; testes Linux do adapter e modelo executados em container arm64 headless. A câmera física, picker/stream Portal e recuperação do serviço precisam ser executados em sessão Linux gráfica/hardware real. | Os testes específicos de Linux existem para as fatias implementadas; o adapter Windows e suas suites ainda precisam ser construídos. Validação física fica registrada como pendente, sem bloquear desenvolvimento. |
| 6. Laboratórios manuais Windows/Linux | Executar suites próprias em máquinas/sessões reais, validar drivers, portal/permissões, áudio, GPU, codecs, DMA-BUF/handles e hotplug. | Registros de ambiente, relatórios da engine, limitações e resultados do usuário. | Critérios mínimos da matriz de testes atendidos ou limitações explícitas aprovadas para a versão inicial. |
| 7. Interoperabilidade RTC/Teams | Adaptador do transporte e estudo de compatibilidade com signaling, SDP, ICE/TURN e operações já usadas pelo app. | Interop autorizado em reunião de teste cobrindo os cenários do documento de Teams. | Chamada real passa sem degradar funcionalidades necessárias; desempenho e ownership de frames documentados. |
| 8. Integração ao aplicativo | Adaptador host separado para integrar a engine validada à UI/app atual. | Testes da aplicação e regressão de reunião por OS. | Integração é uma decisão/entrega separada; não é pré-requisito para desenvolver ou validar o produto standalone. |

## Critérios antes de iniciar a integração ao app

1. A engine e o lab compilam e iniciam sem dependências da aplicação.
2. Câmera, áudio e captura de tela funcionam no Mac real, incluindo permissões, stop/restart e falha de dispositivo.
3. Caminhos acelerados e fallbacks são confirmados em runtime, com registros de backend, cópias, readbacks, formatos e latência.
4. Testes comuns e específicos de Windows/Linux estão implementados e executáveis. Os resultados manuais dessas plataformas ficam identificados como pendentes até que o usuário os rode em hosts reais.
5. Há uma interface RTC estável e uma decisão consciente sobre a biblioteca de transporte; a engine local funciona antes da integração de signaling.
6. Há relatório de baseline reproduzível e limitações conhecidas para cada plataforma já validada.

## Fora do roadmap imediato

- Migrar mensagens, webhooks, monitoramento geral, notificações, calendário ou UI de reunião.
- Recriar signaling, criptografia, congestion control ou codecs de rede do zero.
- Declarar “zero-copy” como resultado apenas por manter handles nativos: cada fronteira precisa de evidência.
- Fazer o estado de Windows/Linux bloquear trabalho ou testes que possam ocorrer no Mac; as validações de hardware ficam pendentes para execução manual.
