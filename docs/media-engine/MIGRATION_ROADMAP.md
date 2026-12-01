# Roadmap — da documentação à integração futura

**Status:** plano de execução ativo. A documentação está criada e a fundação standalone começou; não há integração com o app.

## Princípios de execução

- Construir a engine primeiro como produto standalone dentro do repositório, em workspace Cargo próprio.
- Usar o app Tauri atual e seus fontes como referência funcional e de interoperabilidade, sem dependê-los no build da engine.
- Avançar e executar no Mac disponível. Linux e Windows fazem parte do desenho desde o primeiro dia e seus backends e testes devem ser implementados; ausência de máquinas para validação manual não bloqueia essa implementação.
- Não declarar uma plataforma validada por cross-compilation ou mock. Registrar separadamente compilação, teste simulado, teste de API, teste com dispositivo real e teste manual.
- Não integrar à chamada Teams até a engine isolada cumprir seus gates de saída e o contrato de interoperabilidade ser comprovado.

## Fases

| Fase | Entrega | Validação | Gate de saída |
|---|---|---|---|
| 0. Documentação e decisões | Arquitetura, matriz por SO, detecção de capacidades, renderização, performance, testes, limites e decisões. | Revisão estática concluída; manter documentos sincronizados com implementação. | Escopo standalone, dependências proibidas, interfaces e evidências de sucesso estão explícitos. |
| 1. Workspace e laboratório | Workspace independente, core, relatório e CLI criados. Mac enumera GPUs Metal e câmeras AVFoundation; pede permissão quando necessário, captura frames nativos e importa planos em texturas Metal. Linux sonda sessão, GNOME/KDE/wlroots, X11, Portal, PipeWire, Pulse, ALSA/JACK, V4L2 e Vulkan, incluindo extensões Vulkan anunciadas sem afirmar importação; captura tela via Portal/PipeWire e câmera single-planar V4L2 MMAP para frames CPU com cópias contabilizadas. | 94 testes padrão e Clippy passam no Mac; smoke test real capturou NV12 1920×1080, importou dois planos para Metal e encerrou. 104 testes passam no container Linux arm64, com os testes de câmera física e picker ignorados; Clippy passa. Formatação Rust conferida no Mac. A câmera foi aberta neste turno: 73 frames, autorização TCC já existente, sem novo diálogo. | O lab reporta evidência coletada pelos adapters reais e opera sem Tauri/WebView, Graph, login ou reunião. Câmera física, picker Portal e recuperação real ainda requerem sessão Linux com hardware. |
| 2. Áudio e dispositivos | Enumeração, escolha, start/stop, hotplug e áudio local com callback seguro. | Testes de contrato/mocks em Mac; CoreAudio com dispositivos reais no Mac. | Sem alocação, bloqueio ou I/O no callback; erros de permissão e device removido recuperáveis. |
| 3. Vídeo local no Mac | Captura AVFoundation, pedido assíncrono de permissão e importação dos planos `CVPixelBuffer` em texturas Metal implementados. Próximos passos: seleção de formato/device, recuperação hotplug, comandos/shaders GPU, preview nativo e captura consentida ScreenCaptureKit. | Teste manual Mac capturou NV12 1920×1080, importou dois planos para Metal e encerrou; a permissão já estava autorizada, então o primeiro diálogo ainda não foi exercitado. Testes de hardware seguem ignorados por padrão. | Preview start/stop, troca/removal de device, recuperação, captura de tela e contagem de cópias/readbacks observáveis. |
| 4. Codecs e pipeline local | Encode/decode por VideoToolbox quando suportado e fallback; pipeline sintético/loopback sem Teams. | Testes de formatos e falhas; sessões reais no Mac com propriedades de aceleração registradas. | É possível provar qual backend está ativo e percorrer o pipeline sem transporte Teams. |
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
