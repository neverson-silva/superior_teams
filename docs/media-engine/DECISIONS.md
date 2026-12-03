# Registro de decisões — Native Media Engine

Decisões de escopo para orientar planejamento. “Aceita” define a direção do projeto, mas não substitui prova técnica de APIs, performance ou compatibilidade.

| ID | Decisão | Estado | Consequência / condição de revisão |
|---|---|---|---|
| D-001 | Construir a engine dentro do repositório, em workspace Cargo independente. | Aceita | Não compartilhar build/dependências da aplicação por padrão. Rever somente se uma integração futura demonstrar necessidade concreta. |
| D-002 | Desenvolver e exercitar primeiro em harness/lab próprio, sem embutir na aplicação inicialmente. | Aceita | O lab demonstra lifecycle, dispositivos, captura, render e diagnóstico. Integração Tauri/React é fase posterior. |
| D-003 | Rust é dono do core, lifecycle, filas, capabilities, ownership, telemetria e orquestração. | Aceita | Usar APIs nativas com bindings/FFI confinados nos adapters quando necessário; não exigir APIs de SO escritas integralmente em Rust. |
| D-004 | Priorizar caminho GPU para vídeo e superfícies nativas; manter áudio CPU-first e realtime. | Aceita como direção | Não afirmar que GPU é sempre mais rápida. Seleção por pipeline, compatibilidade e medida; fallback CPU/SIMD permanece explícito. |
| D-005 | Descobrir capacidades reais em runtime por sessão e recurso. | Aceita | API enumerada significa `Advertised`; só uma sessão provada é `Probed`, e caminho em uso é `Active`. |
| D-006 | Tratar macOS, Windows e Linux como backends de primeira classe com capacidades próprias. | Aceita | Linux tem detecção de sessão/Portal/PipeWire/áudio/GPU; não fazer `cfg(target_os)` ou env var ser prova suficiente. |
| D-007 | Executar testes de hardware inicialmente no Mac; implementar backends e testes Linux/Windows sem exigir suas máquinas para continuar. | Aceita | Testes comuns/mocks podem rodar no Mac. Testes reais Linux/Windows permanecem `não executados` até execução manual do usuário. |
| D-008 | Usar APIs e bindings nativos por plataforma; não fazer toda a engine depender de WebRTC/WebView media APIs. | Aceita | A camada RTC é independente dos adapters de captura/render. Uso de biblioteca de transporte RTC segue em decisão própria e POC. |
| D-009 | Manter signaling e compatibilidade Teams fora do primeiro milestone standalone. | Aceita | Primeiro exercitar loopbacks/sources locais. Depois comparar transportes e validar contratos privados em teste autorizado. |
| D-010 | Documentar e medir transferências por fronteira em vez de declarar “zero-copy” genérico. | Aceita | Distinguir cópia CPU, readback, blit GPU, import/export e referência compartilhada. |
| D-011 | Usar D3D11 como hipótese de base inicial no Windows; considerar D3D12 mediante necessidade medida. | Provisória | Rever após POC de captura → efeitos → encode/render, suporte de bindings e comparação de custo/manutenção. |
| D-012 | Usar Vulkan como alvo principal de composição Linux, com EGL/OpenGL como fallback a ser validado. | Provisória | A escolha final depende de compatibilidade real de PipeWire, DMA-BUF, drivers e codecs. |
| D-013 | Escolher harness entre CLI, preview nativo ou ambos durante a fase de fundação. | Em aberto | A opção precisa inspecionar capabilities sem app Tauri; um executável CLI de diagnóstico é requisito mínimo. |
| D-014 | Escolher biblioteca RTC/codec e suas versões depois das POCs de pipeline/interoperabilidade. | Em aberto | Comparar integração nativa, licença, codecs, desempenho, manutenção e Teams interop; não implementar protocolo próprio sem requisito comprovado. |
| D-015 | Priorizar, nesta etapa, uma fatia Linux em KDE Plasma/Wayland com captura consentida via XDG Portal e transporte PipeWire. | Foco anterior; substituído por D-017 | O trabalho e as evidências dessa etapa permanecem válidos e registrados. A prioridade de execução mudou; não remove Linux do escopo final. |
| D-016 | No macOS 14.2+, capturar áudio de saída global com CoreAudio process taps ligados a um aggregate input privado e manter o playback sem mute. | Provisória: integração física validada neste Mac após consentimento TCC; ainda requer validação em outras versões/dispositivos. | O lab embute `NSAudioCaptureUsageDescription`; o início explícito pode apresentar o consentimento TCC. Inventário continua passivo. O teste opt-in capturou o tom reproduzido, confirmou consumo da fila e encerrou o stream; isso não prova compatibilidade universal nem desempenho. |
| D-017 | Priorizar a implementação e validação no macOS durante a fase atual da engine. | Foco histórico; substituído por D-018 | Linux e Windows continuam no escopo multiplataforma. O trabalho e as evidências existentes permanecem válidos; o foco atual mudou sem remover capacidades de nenhuma plataforma. |
| D-018 | Priorizar a implementação e validação da engine no Windows 11 durante a fase atual. | Aceita como foco temporário atual | Preservar integralmente código, testes, checklists e evidências de Linux e macOS. Implementações Windows ficam isoladas no adapter e em `tests/windows/`; mudanças comuns só entram quando necessárias e neutras de plataforma. Não considerar build ou cross-compilation como validação de runtime Windows. |

## Autoridade das decisões

Se uma POC contradizer uma direção marcada aceita/provisória, registrar medições e atualizar este documento antes de incorporar a alternativa à arquitetura. Decisões de hardware/runtime não podem ser fechadas somente por pesquisa documental ou build cross-target.
