# Instruções do workspace — SuperiorTeams Native Media Engine

Estas regras se aplicam a tudo dentro de `native-media-engine/`. Elas complementam as instruções do `AGENTS.md` da raiz do repositório. Em caso de conflito, prevalecem as instruções de maior nível e os pedidos explícitos mais recentes do usuário.

Este arquivo define as fronteiras que toda implementação deve preservar. A arquitetura alvo está sendo construída por fatias; confirme o estado atual no código e em `docs/media-engine/` antes de afirmar que um backend, recurso ou plataforma está pronto.

## 1. Missão e fronteira do produto

Construir primeiro uma engine de mídia independente, Rust-first e nativa por sistema operacional, dentro deste workspace Cargo. O `media-engine-lab` é o harness para descobrir capacidades e exercitar streams locais sem abrir o SuperiorTeams.

A engine pretende resolver, em camadas independentes:

1. descobrir recursos reais da sessão, dispositivos, drivers e APIs disponíveis;
2. iniciar, monitorar, parar e recuperar captura de câmera, tela, janela, microfone e áudio de sistema;
3. preservar ownership, timestamps, formatos e sincronização A/V entre callbacks, filas e workers;
4. importar e processar vídeo em recursos GPU nativos quando isso for suportado e vantajoso, com fallback CPU explícito;
5. selecionar encoder, decoder, compositor e rota de áudio por formato, device e resultado de inicialização;
6. expor métricas e evidências que digam o que foi anunciado, sondado, iniciado e realmente usado;
7. permitir testes comuns e testes específicos de cada SO sem precisar integrar ao app ou a uma reunião Teams.

O core da engine, as filas, a sessão, o ownership e a telemetria são responsabilidade de Rust. “Rust-first” **não** significa reimplementar APIs dos sistemas operacionais em Rust: adapters podem usar bindings nativos ou FFI encapsulada.

### Fora do escopo standalone inicial

- Login, autenticação, Microsoft Graph, mensagens, calendário, webhooks, notificações e estado geral do SuperiorTeams.
- UI React, WebView, Tauri, `src-tauri`, stores do frontend ou apresentação de frames por canvas/WebGL.
- Signaling, chamadas Teams ou compatibilidade de protocolo presumida. A fronteira RTC é um contrato futuro e substituível.
- Declarar a engine pronta para integração porque uma API foi enumerada, um binário compilou ou um mock passou.

### Execução headless e provas visuais

- A engine e o `media-engine-lab` devem funcionar por API/CLI sem janela de produto, WebView ou interação manual com o usuário.
- Não construir interfaces de câmera, reunião, controles ou preview como parte da engine. A integração futura consumirá os contratos e surfaces nativas dentro do SuperiorTeams.
- Uma ferramenta visual nativa só é permitida como teste/diagnóstico opt-in quando for necessária para provar captura/apresentação; ela não pode ser requisito do caminho headless, do CI ou do uso futuro da engine.
- Pickers e prompts de privacidade pertencem ao sistema operacional e só podem aparecer quando a API testada exige consentimento/seleção. Se a prova exigir interação, manter o teste isolado/opt-in e automatizá-lo com REA/CUA quando suportado; nunca descrever a janela do sistema como UI da engine.
- Prefira validar processamento por frames sintéticos e métricas headless; use câmera/áudio/tela reais quando a evidência depender de hardware.

Não adicione dependências da aplicação a este workspace nem mova a engine para dentro de `src-tauri`. A integração futura exige decisão separada e não é pré-requisito para desenvolver a engine.

## 2. Arquitetura obrigatória: Hexagonal-first

Toda implementação deve respeitar Ports and Adapters. As dependências Cargo seguem estas direções:

```text
media-engine-lab → media-engine
media-engine → media-application, media-platform, media-core
media-platform → media-application, media-core
media-application → media-core
```

- **Domínio:** `media-core` possui formatos, estados, lifecycle, limites de filas, classificação de evidência e política neutra de seleção. Mantenha SDKs, handles concretos, Linux/Windows/macOS, UI e I/O fora do domínio.
- **Application Services:** `media-application/src/services/` agrupa operações existentes por responsabilidade coesa: Foundation (`DeviceService`, `PermissionService`, `DiagnosticsService`), Audio, Camera, Video e Screen Sharing. A aplicação e as portas pertencem ao mesmo crate; `src/ports/` mantém contratos outbound pequenos por capacidade. **Não adote Use Case per Operation:** não crie uma struct/arquivo com `execute()` para cada ação. Métodos de service devem ter nomes semânticos; não crie módulos vazios para Meetings/RTC ou services formais de Hardening enquanto não houver comportamento real.
- **Entrada e composição:** `media-engine` expõe a API pública organizada por service: `engine.audio()`, `engine.camera()`, `engine.video()`, `engine.screen_sharing()`, `engine.devices()`, `engine.permissions()` e `engine.diagnostics()`. `MediaEngine::for_host` monta o grafo do target; `with_adapters` injeta os adapters no construtor dos services. Mantenha a injeção explícita, sem service locator, dependência oculta ou singleton global. A composição seleciona backend com evidência, respeitando compatibilidade de formato/recurso e fallback; preserve a negociação nativa quando ela for própria da capacidade.
- **Saída:** `media-platform/src/adapters/` traduz ports para implementações em `macos/`, `linux/` e `windows/`. Gate módulos de I/O nativo e dependências de SDK com `cfg(target_os)`. Políticas Linux puras ficam em `media-platform/src/linux_model.rs` e podem ser testadas com fixtures em outros alvos. Preserve detecção independente da sessão gráfica e do backend de áudio.
- **Hosts e exceções:** o Lab usa a fachada para fluxos de alto nível. Loops de UI, consentimento do SO, criação de superfícies de janela, inspeção de recursos nativos e benchmarks de adapter podem precisar de tipos concretos na borda. Registre a chamada, a justificativa e o limite no documento de arquitetura. Testes nativos podem exercitar o adapter diretamente quando o comportamento sob teste é específico dele.
- **Ciclo de vida:** a aplicação coordena estados e propaga erros. O adapter mantém propriedade de handles, recursos de callback e workers e libera operações parciais. Preserve o erro nativo, a fase e detalhes recuperáveis. Limite todas as esperas. Mantenha chamadas que exigem main thread ou apartment no contexto indicado pelo SO. Prefira operações síncronas para comandos imediatos e explicite cancelamento, deadlines e ownership em contratos assíncronos ou quando houver delegação a worker.
- **Caminho de mídia:** a aplicação controla inicialização, parada e composição. Mantenha filas e callbacks no adapter ou core conforme a propriedade, com dispatch estático quando possível. Um port não deve forçar cópia, readback, serialização, alocação ou travessia de thread. Frames continuam a carregar `NativeFrameResource` quando o caminho existente for nativo.
- **Testes:** mantenha testes de domínio e contratos em `tests/common/`, testes dos Application Services e da composição em `tests/common/application_services.rs`, testes de adapter sob cada plataforma e testes E2E pela API pública quando aplicável. Use fakes para erros de serviço/lifecycle e mantenha a evidência física nos testes nativos. Registre todos em `tests/Cargo.toml`.

As diretrizes de isolamento entre plataformas, evidência de runtime e permissão da execução seguem as seções abaixo.

## 3. Isolamento rígido entre plataformas

### Regra padrão

Uma mudança específica de macOS deve afetar somente o adapter macOS, suas dependências condicionadas ao target, seus testes `tests/macos/` e a documentação diretamente relacionada. Uma mudança específica de Linux ou Windows segue a mesma regra. **Não altere outro adapter para acomodar a implementação de um SO.**

```text
macOS-only  → media-platform/src/{macos/**,adapters/macos.rs}     + tests/macos/**
Linux-only  → media-platform/src/{linux/**,linux_model.rs,adapters/linux.rs} + tests/linux/**
Windows-only→ media-platform/src/{windows/**,adapters/windows.rs} + tests/windows/**
Common      → media-core/** ou media-application/**              + tests/common/**
```

A fachada em `media-platform/src/lib.rs` e os manifests podem receber a pequena alteração de ligação necessária para expor um módulo ou dependência condicionada por target. Isso não autoriza espalhar a implementação por outros SOs.

### Quando código comum pode mudar

Só mova ou altere código em `media-core` quando o conceito for realmente compartilhado: contrato de frame/áudio, lifecycle, evidência, telemetria, backpressure, seleção neutra de backend ou ownership independente de API nativa.

Se uma necessidade específica revelar que falta um contrato comum:

1. documente o problema em termos neutros de plataforma;
2. mude o menor contrato comum possível;
3. acrescente ou atualize o cenário em `tests/common/`;
4. adapte cada consumidor sem apagar capacidades ou semânticas próprias do OS;
5. compile e rode os contratos comuns para todos os alvos autorizados pela fase vigente; durante a reorganização hexagonal definida em `docs/media-engine/PLATFORM_CHECKLIST.md`, compile e execute somente no macOS e limite Linux/Windows a análise estática, sem cross-compilar;
6. atualize as documentações de arquitetura, matriz e limitações.

Não faça uma mudança comum para evitar terminar um adapter corretamente. Não faça um adapter retornar dados inventados só para caber em uma API comum estreita.

### Proibições de acoplamento

- Não coloque `objc2`, AVFoundation, CoreAudio, Metal, Win32, Media Foundation, WASAPI, PipeWire, V4L2, X11, Wayland, Vulkan ou tipos FFI em `media-core`.
- Não condicione comportamento de core em `cfg!(target_os = ...)`, variáveis de ambiente ou distribuição. `cfg(target_os)` controla compilação/ligação do adapter, não prova capacidade em runtime.
- Não crie um módulo “universal” cheio de branches `if macOS / Windows / Linux` para acesso a device. Separe adapters e exponha somente contratos que tenham semântica comum real.
- Não inclua headers, handles, nomes de serviços ou formatos específicos de um OS em tipos neutros, exceto como payload opaco claramente isolado e com lifetime/ownership definido.
- Não edite código, dependências ou testes de outra plataforma apenas para fazer uma plataforma compilar. Se uma alteração ao contrato exigir trabalho nos três adapters, trate-a como uma mudança multiplataforma explícita e valide cada lado.
- Não use crates/serviços de mídia externos já usados pela aplicação como motor oculto da engine sem decisão registrada e revisão de arquitetura.

O objetivo é oferecer comportamento comum verificável onde o conceito é comum e liberdade de implementação nativa onde os sistemas diferem. Não force os três SOs a terem o mesmo backend, sequência interna, capacidade ou fallback.

## 4. Responsabilidade nativa por plataforma

Os nomes abaixo são direções arquiteturais e não declarações de suporte já concluído. Sempre confirme suporte, formato e comportamento no runtime do host.

| Plataforma | Caminhos nativos prioritários | Ownership e integração GPU a preservar |
|---|---|---|
| macOS | AVFoundation para câmera; CoreAudio/Audio Units para áudio; ScreenCaptureKit e consentimento do sistema para tela/janela; VideoToolbox para encode/decode; Metal para import/processamento/render. | Reter `CVPixelBuffer`/`IOSurface` e seus planos enquanto consumidores os usam; manter callbacks AVFoundation e liberação de recursos em filas/thread apropriadas; registrar import Metal, blit e cópia separadamente. |
| Windows | Media Foundation para câmera e codecs; WASAPI para captura/reprodução/loopback; Windows Graphics Capture para tela/janela; D3D11 como base inicial de GPU, DXGI para surfaces compartilhadas. D3D12 exige POC/medição que justifique seu custo. | Preservar `IMFSample`, `ID3D11Texture2D`, identidade/LUID do adapter, fences/keyed mutex quando exigidos e lifecycle do device/swap chain. Não converter tudo a buffers CPU por conveniência. |
| Linux | Detectar V4L2 e PipeWire como fontes de câmera; XDG Desktop Portal + PipeWire para captura consentida de tela em Wayland/XWayland; X11 Portal preferido e fallback XComposite/XDamage/XShm/readback somente quando permitido e comprovado; PipeWire/pipewire-pulse/PulseAudio/ALSA por capacidades reais; JACK opcional; Vulkan como caminho de composição e EGL/OpenGL como fallback avaliado; VA-API/NVENC/NVDEC segundo device/runtime. | Preservar DMA-BUF/DRM PRIME, planos, modifier, device, descritores e fences quando a negociação real permitir. MMAP V4L2 com cópia CPU é fallback medido e deve ser contabilizado, não chamado de GPU/zero-copy. |

### Linux requer detecção por sessão e capability

#### Ferramentas de automação do desktop

- Use o MCP `kde-mcp-wayland` somente quando a sessão ativa for KDE Plasma 6 sobre Wayland: confirme `XDG_SESSION_TYPE=wayland`, `XDG_CURRENT_DESKTOP` contendo `KDE` e disponibilidade de KWin na sessão. Ele é a ferramenta preferida para observar e automatizar KDE nesse perfil; não o use em X11/Xorg ou em outro desktop/compositor.
- Use o MCP `linux-computer-use-xorg` somente quando a sessão ativa for X11/Xorg: confirme `XDG_SESSION_TYPE=x11` e `DISPLAY` definido. Essa ferramenta é exclusiva de Xorg; nunca a use em Wayland/XWayland e nunca execute `setup-wayland` ou configure input virtual para contornar essa restrição.
- Escolha pela sessão real do desktop, não apenas por variável herdada por uma shell ou IDE. Se a sessão não puder ser confirmada, limite-se a inspeção sem automação até confirmar o tipo de sessão.
- REA é destinado à investigação e engenharia reversa; não o trate como ferramenta de controle do desktop.

Linux não é um backend homogêneo. A implementação deve detectar a combinação efetiva de sessão, compositor, serviços, devices, permissões, GPU e drivers. Considere, no mínimo:

- Sessão Wayland nativa, X11/Xorg e XWayland/mista; não deduza o estado só de `$DISPLAY`, `$WAYLAND_DISPLAY` ou `$XDG_SESSION_TYPE`.
- GNOME/Mutter, KDE/KWin, wlroots e ambientes desconhecidos; combine conexão/protocolo com owners D-Bus e registre a fonte da evidência.
- XDG Desktop Portal: serviço/interface/versão, seleção/cancelamento, retorno de `Start`, streams e FD. Portal anunciado não significa backend funcional.
- PipeWire: conexão, registry, node, negociação, type de memória e falhas de stream. Diferencie `MemPtr`, `MemFd`, `DmaBuf`, `MemId` e tipo desconhecido quando observáveis.
- Áudio: PipeWire nativo, compatibilidade pipewire-pulse, daemon PulseAudio real, ALSA e JACK. Não inicie serviço implicitamente para fazê-lo “passar”.
- Câmera: permissão de leitura de `/dev`, existência do nó, capability de captura, single/multi-planar, formatos, I/O streaming e MMAP. Diferencie ausência, acesso negado, nó não compatível, device ocupado e device removido.
- GPU/drivers: vendor, device type, API/driver version, extensions e suporte por formato/device. Uma extensão anunciada não prova importação, modifier, sincronização nem apresentação.
- Falhas e timeouts: serviço ausente, D-Bus indisponível, sessão sem GUI, device sem acesso, driver/software fallback e hardware parcial.

Wayland/XWayland deve respeitar consentimento via Portal para captura de tela. Cancelamento, negação, revogação, falha de FD ou stream inválido jamais justificam contornar o picker. Para X11, fallback direto só pode ser selecionado depois de verificar a disponibilidade do Portal segundo a política documentada e registrar a razão.

## 5. Capabilities e evidência

Use os estados comuns existentes (`Unknown`, `Advertised`, `Probed`, `Active`, `Failed`) com esta semântica:

- `Unknown`: não foi possível verificar ou a sondagem não foi executada.
- `Advertised`: API, extensão, formato, dispositivo ou serviço anuncia a possibilidade.
- `Probed`: a engine tentou a operação delimitada e obteve prova observável de que abriu/negociou.
- `Active`: o backend participa do pipeline desta sessão, não apenas está instalado.
- `Failed`: uma tentativa identificável falhou; preservar código, motivo, OS e contexto disponíveis.

Cada report deve separar build, descoberta e execução. Registre, quando aplicável: OS/versão, sessão/compositor, device e identificador estável, API/backend, formato/resolução/FPS/sample rate, permissões, resultado, motivo de falha, timestamp e etapa do pipeline.

Não infira `Active` a partir de `cfg`, enumeração, extensão Vulkan, nome do driver, variável de ambiente, build cross-target, mock ou simples criação de objeto. Não transforme falha em lista vazia ou `Unsupported` genérico quando a causa puder ser reportada. Preservar erro acionável faz parte do contrato.

## 6. GPU, memória, callbacks e tempo real

### Vídeo e GPU

- Prefira manter buffers/surfaces nativos ao longo de captura → processamento → preview/encoder sempre que formato, API, sincronização e device coincidirem.
- GPU-first é prioridade de investigação, não licença para presumir que GPU é mais rápida. Selecione caminho por capability/negociação e, após existir benchmark comparável, por medida.
- Use CPU/SIMD como fallback explícito quando import ou processamento GPU não for suportado, mais estável ou vantajoso.
- Não denomine o pipeline “zero-copy” porque um handle foi compartilhado. Instrumente cada fronteira: referência retida, import/export, CPU copy, CPU readback, GPU blit/conversão e bytes aproximados.
- Cada handle tem owner e lifetime. Não exponha handle cru sem retenção, sincronização e regra de thread. Se uma API for thread-affine, encaminhe operação/liberação para seu executor/queue proprietário; wrappers `Send + Sync` só podem permitir operações realmente seguras.
- Limite filas, buffers e retenção de surfaces. Considere `stop`, remoção de device, encerramento de sessão, fence pendente e erro de callback.
- A fila de vídeo pode descartar frames antigos para priorizar baixa latência, mas deve contar descartes e devolver o recurso substituído ao adapter para liberar/reciclar corretamente.

### Áudio realtime

- Áudio é CPU-first e realtime. Callback de entrada/saída não deve alocar ou desalocar memória, bloquear em mutex, fazer I/O, logging, espera indefinida ou executar trabalho não limitado.
- Pré-alocar blocos/pools no worker de controle e transferir buffers por filas limitadas. Overflow/underflow deve ter política e contador explícitos; nenhuma fila pode crescer sem limite.
- Ao rejeitar um bloco, preservar ownership e permitir devolvê-lo/reciclá-lo fora do callback. Não descartar silenciosamente um `Vec`/recurso grande no caminho realtime.
- O contrato comum atual representa amostras `f32` intercaladas; conversão de formato, sample rate ou canais ocorre no adapter/processador designado e deve ser medida. Preserve sequence, timestamp monotônico, canais e quantidade de frames.
- Mantenha clock de captura e playout e meça jitter/drift A/V. AEC requer referência de reprodução alinhada. Resampling, VAD, denoise e AGC são etapas separáveis, testáveis e desligáveis por capability.
- Nunca deixe composição de vídeo, renderer, encoder ou WebView bloquear áudio.

## 7. Lifecycle, falhas e privacidade

- Faça startup e shutdown explícitos, canceláveis e com timeout apropriado. Não bloqueie abertura de janela/harness ou thread de controle em enumeração ou permissão sem limite.
- `stop` deve ser seguro/idempotente; liberar callback, stream, FD, buffer, texture, fence e worker mesmo após falha parcial.
- Trate dispositivo ocupado, ausência de formato, permissão negada/revogada, hotplug, sessão suspensa, serviço reiniciado, stream quebrado e perda de GPU como estados recuperáveis quando possível.
- Uma nova tentativa deve ser limitada, observável e não contornar consentimento. Preserve primeiro erro e erro final para diagnóstico.
- Inventário de capability não solicita permissão e não abre stream, a menos que a API tenha sido chamada explicitamente como probe/documentado.
- Testes padrão não devem acionar câmera, microfone, captura de tela, picker, gravação ou reset de TCC. Testes de hardware/permissão são manuais/`#[ignore]` com motivo claro e comando no documento apropriado.
- Uma permissão já concedida pode fazer o SO não mostrar prompt novamente. Não redefina ou revogue TCC nem altere privacidade do sistema para forçar diálogo sem pedido explícito do usuário.

## 8. Organização obrigatória dos testes

Todos os testes devem estar em arquivos separados sob `native-media-engine/tests/`, organizados por alcance. **Não crie testes em `src/`, `crates/*/tests/`, nem módulos `#[cfg(test)]` ou `mod tests` no código de produção.** Isso inclui testes unitários: a preferência do projeto é mantê-los externos e visíveis na árvore `tests/`.

```text
tests/
  Cargo.toml                       # package agregador/registro dos testes
  common/                           # contratos neutros obrigatórios em todos os SOs
  linux/                            # detecção, política e adapters Linux
  macos/                            # APIs e hardware Apple
  windows/                          # APIs e hardware Windows
  fixtures/                         # fixtures compartilhadas, se necessárias
```

- Um arquivo de teste por tema/contrato; use nomes que descrevam comportamento, por exemplo `audio_contracts.rs`, `runtime_detection.rs`, `camera_capture_lifecycle.rs`.
- Registre cada arquivo explicitamente em `tests/Cargo.toml`; não esconda testes em glob implícito, `build.rs` ou código de produção.
- Testes de contrato neutro ficam em `tests/common/` e devem rodar nos três alvos.
- Testes sem chamadas nativas mas focados em uma política Linux ficam em `tests/linux/` e podem ser executados no Mac contra fixtures/modelos; o resultado prova a política, não o runtime Linux.
- Testes que chamam APIs nativas ficam na pasta do SO correspondente e usam `cfg(target_os)`/alvos corretos. Nunca rotule teste compilado no Mac como integração Linux/Windows.
- Prefira providers/adapters fake injetáveis para enumerar combinações e falhas. Não dependa de câmera, microfone, rede, D-Bus, Portal, compositor, GPU ou ordem de execução nos contratos comuns.
- Teste tanto sucesso quanto indisponibilidade, permissão, timeout, overflow, stop, falha parcial e recuperação. Verifique métricas, causa e backend escolhido, não apenas `is_ok()`.
- Não aumente a API de produção apenas para facilitar fixture/teste; qualquer API exposta deve ser justificável ao usuário da engine.
- Se uma falha nativa pós-aquisição de recurso não puder ser reproduzida sem corrida de hardware, pode existir fault injection de integração sob feature Cargo explicitamente test-only. Mantenha a feature desativada por padrão, habilite-a apenas na dependência do package `tests`, use o ponto de falha real do adapter e não exporte setter/API ao Lab ou aos crates de produto. O caminho normal deve compilar sem a feature e nunca consultar os gatilhos de fault injection.
- Um teste físico pode ser `#[ignore]` com mensagem exata do que exige. Registre separado: compilado, executado com mock, API iniciada, hardware real, manual e não executado.

### Matriz Linux obrigatória

Linux recebe atenção especial por sua diversidade. Para cada detector/adapter novo, modele cenários reproduzíveis (fixtures e providers falsos) para pelo menos:

- Wayland, X11, XWayland/misto, sessão ausente/headless, env var inconsistente e compositor desconhecido;
- GNOME/Mutter, KDE/KWin, protocolo wlroots, owner D-Bus ausente/recusado/timeout e valores desconhecidos;
- Portal ausente, presente mas interface/versão insuficiente, sessão criada, picker aceito/cancelado, `Start` negado/falho, FD inválido/fechado e stream ativo/interrompido;
- PipeWire disponível/indisponível, conexão recusada/timeout, registry vazio, node removido, formatos incompatíveis, tipos de memória `MemPtr`/`MemFd`/`DmaBuf`/`MemId`/desconhecido, restart limitado e preservação de consentimento;
- áudio PipeWire, pipewire-pulse, PulseAudio real, ALSA, JACK disponível/ausente e misturas; não iniciar servidores como efeito colateral;
- `/dev` inacessível versus sem câmera; nó não captura, device ocupado/removido, single/multi-planar, MMAP ausente, formato atual preferido, negociação fallback, stride/dimensão inválida, timeout e queue cheia;
- GPU Intel/AMD/NVIDIA/virtual/software/ausente/desconhecida, versões de API/driver, extensão anunciada mas tentativa/import incompatível, DMA-BUF modifier/fence não suportado e fallback EGL/CPU quando aplicável.

Testes puros devem poder variar esses cenários sem modificar `std::env` global concorrente e sem depender de serviços da máquina do desenvolvedor. Use injeção explícita de ambiente, probe ou capability snapshot. Teste cada distinção de resultado; “Linux disponível” não pode ser um único booleano.

### Cobertura macOS e Windows

- macOS: permission `not determined/authorized/denied/restricted`, inventário sem abrir stream, device ausente/ocupado, formato/pixel buffer, retenção e liberação na queue correta, stop antes/depois do primeiro frame, import Metal e ausência de leak após stop. Casos que mostram prompt ou usam hardware ficam opt-in.
- Windows: Media Foundation startup/enumeração/permissão/device ocupado/removido; WASAPI endpoint/clock/loopback/underflow; WGC aceito/cancelado/negado; D3D11/DXGI adapter identity, recurso compartilhado/fence/device lost; formatos e fallback de codecs por versão/driver. Testes fake rodam sem device; integração real exige Windows.

## 9. Dependências, bindings e segurança

- Coloque dependências nativas em seções Cargo condicionadas ao target (ex.: `[target.'cfg(target_os = "linux")'.dependencies]`). Dependências realmente neutras ficam no workspace somente quando usadas pelo core comum.
- Não instale crate, serviço, daemon ou runtime em nível global para completar o build do workspace. Documente libs de sistema requeridas nos comandos/CI de plataforma.
- Prefira bindings Rust existentes e versionados. Se FFI for necessária, mantenha-a dentro do adapter do SO, com bloco `unsafe` mínimo, invariantes escritas perto do código, ownership claro, tratamento de erros nativos e testes de contrato.
- Não transmute handles entre plataformas nem reinterprete ponteiros/FDs como formatos comuns. Diferencie `Owned`/`Borrowed` e transferência de ownership; duplicar FD/handle deve ser explícito.
- Não capture panics para ocultar corrupção/erro de protocolo. Em fronteiras de callback, converta erros para estado/telemetria controlados sem unwinding através de FFI.
- Fixe/atualize `Cargo.lock` do workspace de forma intencional. Dependência nova exige razão: API necessária, maturidade/manutenção, licença, impacto em build dos três SOs e possibilidade de exercitar em CI.

## 10. Documentação: fonte apropriada por pergunta

Antes de mudar uma área, leia `native-media-engine/AGENTS.md` e a documentação específica. Não replique tabelas de arquitetura em um documento novo quando uma seção já for autoridade; atualize a fonte e os resumos afetados.

| Preciso decidir ou alterar… | Leia primeiro |
|---|---|
| Fronteiras, crates, ownership e fluxo da engine | [`docs/media-engine/ARCHITECTURE.md`](../docs/media-engine/ARCHITECTURE.md), [`DECISIONS.md`](../docs/media-engine/DECISIONS.md) |
| API/backend por SO, Linux runtime e fallbacks | [`PLATFORM_CAPABILITIES.md`](../docs/media-engine/PLATFORM_CAPABILITIES.md), `TECHNOLOGY_RESEARCH.md` |
| Pixel buffers, DMA-BUF, GPU import, surfaces e cópias | [`NATIVE_RENDERING.md`](../docs/media-engine/NATIVE_RENDERING.md), [`PERFORMANCE_BASELINE.md`](../docs/media-engine/PERFORMANCE_BASELINE.md) |
| Onde ficam e que evidência exigem os testes | [`TEST_MATRIX.md`](../docs/media-engine/TEST_MATRIX.md), este arquivo |
| Limitações conhecidas, confiança e validação faltante | [`KNOWN_LIMITATIONS.md`](../docs/media-engine/KNOWN_LIMITATIONS.md), [`README.md`](../docs/media-engine/README.md) |
| Ordem de trabalho, gates e futura integração RTC/Teams | [`MIGRATION_ROADMAP.md`](../docs/media-engine/MIGRATION_ROADMAP.md), `TEAMS_INTEROPERABILITY.md` |

Quando alterar implementação, atualize os documentos cujo conteúdo ficou diferente do código, especialmente `TEST_MATRIX.md` e `KNOWN_LIMITATIONS.md`. Diferencie sempre “planejado”, “compila”, “probe/inventário”, “API aberta”, “stream ativo”, “hardware testado” e “benchmark medido”. Não mantenha contagens antigas de testes, devices, frames ou importações.

## 11. Processo obrigatório para implementar uma fatia

1. Confirme o estado do workspace, o diff preexistente e as instruções locais. Preserve trabalho não relacionado.
2. Leia o contrato, a matriz e a limitação relevante antes de editar; localize todos os callers e o adapter dono do recurso.
3. Declare internamente o escopo da mudança: `common`, `macos`, `linux`, `windows` ou `cross-platform`. Se for específica, mantenha diff específico.
4. Defina semântica de erro, lifecycle, permission, formato, ownership, sincronização e telemetria antes de adicionar happy path.
5. Implemente a fatia menor, nativa e reversível no adapter apropriado. Preserve os outros adapters inalterados.
6. Acrescente os testes em arquivos externos na pasta correta; use mocks/fixtures para cobrir variantes indisponíveis sem hardware.
7. Execute as verificações autorizadas para o alvo; para mudanças comuns, teste a matriz de alvos suportados quando a fase permitir. Na reorganização hexagonal vigente, a autorização de build/teste é macOS; não compile nem execute Linux/Windows, e registre esses alvos como pendentes de validação nativa. Se uma ferramenta/plataforma não estiver disponível, registre a limitação exata em vez de declarar sucesso.
8. Atualize arquitetura/matriz/limitações e comando de reprodução. Atualize CI se uma nova dependência de build/target for necessária.
9. Revise `git diff` e `git diff --check`; confirme que nenhum SO alheio ou aplicação Tauri recebeu mudança incidental.
10. Informe o que mudou, por que, quais comandos realmente passaram, testes ignorados e o que continua sem prova em hardware.

### Comandos de validação do workspace

Executados a partir de `native-media-engine/` quando autorizados pela tarefa:

```sh
cargo fmt --all -- --check
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo run --bin media-engine-lab -- capabilities
```

Fluxos de hardware são manuais e separados da suíte padrão. Exemplos documentados incluem `cargo run --bin media-engine-lab -- camera-capture --seconds 5`, captura Metal opcional no Mac e `screen-capture`/câmera V4L2 em Linux gráfico/com dispositivos. Confirme o comando exato na documentação atual; não rode captura física, abra picker ou altere permissão só para “validar um build”.

Mantenha CI com uma matriz real de macOS, Windows e Linux. Em cada runner execute formatação, todos os testes externos de workspace e Clippy. Instale somente dependências de desenvolvimento documentadas para aquele runner. O teste CI prova o alvo e os casos que executou; não substitui teste manual de câmera, áudio, GPU, compositor, picker ou codec.

## 12. Critérios de conclusão de uma mudança

Uma fatia só está concluída quando:

- A implementação reside no core neutro ou no adapter correto e preserva a separação entre SOs.
- O contrato e os erros são testáveis sem hardware; os testes vivem exclusivamente em `tests/` e cobrem sucesso, limites e falhas relevantes.
- Os alvos afetados compilam e suas suítes disponíveis passam. Se outro OS não pôde ser validado, isso aparece como limitação e não como suporte confirmado.
- Ownership, memória limitada, sincronização, lifecycle, permissões e recuperação estão definidos; nenhum callback depende de operação sem limite.
- Capabilities/relatórios mostram a evidência real e distinguem API anunciada, probe e backend ativo.
- Métricas contabilizam cópias/readbacks/blits quando há transferência; não há alegação de “zero-copy” ou aceleração sem prova.
- Documentação e estado do roadmap refletem o que foi implementado e o que permanece pendente.
- `git diff --check` passa e mudanças de outra plataforma/aplicação permanecem intactas.

O marco standalone só termina após os gates descritos em `docs/media-engine/MIGRATION_ROADMAP.md`. Um mock ou compilação cruzada não fecha gate de hardware nem autoriza integração à chamada Teams.


ESTE É UM LINUX TEMPORARIO, senha never123