# Arquitetura do Superior Teams Desktop


## Visão geral de capacidades

Todas as escolhas abaixo são propostas de implementação. A presença de uma API em uma plataforma ainda requer prova no Superior Teams Desktop.

| Capacidade | Implementação inicial | Ampliação prevista |
| --- | --- | --- |
| Captura de câmera | `native-media-engine` VideoIoService e adaptadores de plataforma | Reenumerar dispositivos após hot-plug e manter preview via engine |
| Microfone e alto-falantes | `native-media-engine` CallAudioPort e AudioService | Adaptadores de plataforma e troca de dispositivo durante a chamada |
| Captura de monitor e janela | `native-media-engine` VideoIoService com adaptadores de plataforma | Importação de superfícies e áudio compartilhado |
| Frames e preview | Superfícies nativas com apresentação GPUI | `RenderImage` para compatibilidade quando o renderer não importar a superfície |
| Foto e gravação | Frame de câmera para foto, muxer para gravação quando requerida | Captura fotográfica em resolução própria e mais formatos de container |
| Áudio de arquivos e vídeo de anexos | Demux MP4 da integração local; decoders e saída de áudio via `native-media-engine` | Expandir formatos somente quando necessário |
| Codecs de chamada | H.264 e Opus pelas portas de codec/áudio do `native-media-engine` | Aceleração e fallback dependem dos adaptadores disponíveis em cada alvo |
| Efeitos de áudio e vídeo | WebRTC APM para voz e `wgpu` para composição | Sonora como candidato Rust, ONNX para efeitos de fundo e mixer estéreo para reprodução |
| Comunicação em tempo real | `webrtc` assíncrono e a sinalização Teams existente | O core Sans-I/O `rtc` fica encapsulado pelo driver |

## 1. Objetivo arquitetural

Integrar bibliotecas especializadas e APIs de plataforma para áudio, vídeo, câmera, compartilhamento de tela e efeitos. A arquitetura de mídia prioriza superfícies nativas e codecs de hardware, com um caminho portátil de referência e recuperação.

A aplicação deve utilizar uma arquitetura inteiramente nativa, sem depender de tecnologias de renderização web.

### Requisitos fundamentais

- Zero WebView.
- Zero Chromium.
- Zero Electron.
- Zero Tauri.
- Zero dependências de Qt, QML, Qt Multimedia, CXX-Qt e Qt WebEngine.
- GStreamer fora da implementação inicial.
- Zero dependência de navegador embutido.
- Zero implementação própria do protocolo WebRTC.
- Zero reimplementação desnecessária de codecs.
- Captura através de bibliotecas Rust e APIs nativas existentes.
- Rust como linguagem do core, da interface e da orquestração.
- C/C++ somente através de bindings de bibliotecas especializadas quando necessário.

### Autenticação Microsoft: exceção temporária e isolada

A pedido explícito do produto, a autenticação interativa utiliza novamente o retorno Microsoft `https://login.microsoftonline.com/common/oauth2/nativeclient`, com Authorization Code + PKCE. O client ID atual não aceita o retorno loopback que foi tentado no navegador externo (`AADSTS50011`). A recuperação silenciosa de sessão continua sendo prioritária; apenas a entrada interativa cria uma WebView do sistema via Wry 0.58.2, isolada na janela de autenticação.

O adaptador `ui/auth/native_login_browser.rs` recupera o mecanismo anterior a `e0dd3747`, sem restaurar os fluxos antigos de cache ou inicialização. Não há browser durante abertura normal, chat ou reuniões. O retorno é interceptado e validado pelo core OAuth; a WebView é descartada antes da troca de código e do bootstrap. Erro, timeout, cancelamento, fechamento ou saída também destroem a instância e encerram a tarefa de eventos. A entidade GPUI pode continuar viva, mas não retém o browser. O contexto é efêmero; access tokens continuam somente na memória e refresh tokens no cofre do sistema.

No macOS/Windows o controle é filho da janela GPUI. No Linux/Wayland o Wry exige um host GTK; esse host tem o mesmo proprietário de ciclo de vida e é destruído com o browser, sem voltar ao antigo adaptador X11. A execução deve ser validada separadamente em cada sistema. Esta é uma exceção restrita à autenticação, não uma autorização para conteúdo web no restante da aplicação.

### Metas de implementação

- Renderização acelerada por GPU.
- Suporte multiplataforma:
  - macOS.
  - Windows.
  - Linux.
- Baixo consumo de memória.
- Baixo consumo de CPU.
- Baixa latência.
- Alta estabilidade.
- Arquitetura modular.
- Aproveitamento de aceleração por hardware.
- Zero-copy sempre que tecnicamente possível.

A coordenação em Rust controla fontes, tracks, relógios e ciclo de vida. Os adaptadores encapsulam as APIs de plataforma e os bindings necessários.

---

## 2. Stack tecnológica definitiva

### 2.1. Interface gráfica

| Tecnologia | Responsabilidade |
| --- | --- |
| GPUI | Janelas, árvore de elementos, desenho, foco e ações |
| Rust | Views, componentes e layout da aplicação |
| GPUI e `resvg` | Ícones e rasterização de SVG quando necessária |
| `image` | Decodificação de imagens e GIFs |
| `hayro` | Rasterização de páginas PDF para o preview nativo |
| `wgpu` e WGSL | Processamento GPU da mídia onde houver uma integração viável com o renderer |

As funções de renderização compõem elementos a partir de estado pronto. Rede, persistência, decodificação e processamento de mídia executam fora do render e da thread de interface.

### 2.2. Core e videoconferência

| Área | Primeira escolha | Alternativa ou limite |
| --- | --- | --- |
| Interface e janelas | GPUI e componentes Rust do aplicativo | Fixar a versão ou revisão após validar a interface e o vídeo nos três sistemas. [GPUI](https://gpui.rs/examples/) |
| Core e persistência | Rust, Tokio, Serde, Reqwest, Tokio Tungstenite e RocksDB | RocksDB é encapsulado no adapter local; domínio, aplicação e UI usam contratos do Superior Teams. |
| Áudio, câmera e compartilhamento | `native-media-engine` por portas hexagonais e adaptadores de plataforma | O GPUI coordena serviços do engine sem depender de uma implementação de UI externa. |
| Transporte de reunião | `webrtc` assíncrono com a sinalização e a transformação SDP Teams existentes | O crate `rtc` é o core Sans-I/O usado internamente pelo `webrtc`. [rtc](https://docs.rs/rtc/) · [webrtc](https://docs.rs/webrtc/) |
| Codecs da primeira reunião | H.264 pelo `native-media-engine` e Opus pelo CallAudioPort do engine | A aceleração e o fallback dependem dos adaptadores disponíveis em cada alvo. [openh264](https://docs.rs/openh264/) |
| Processamento de áudio | WebRTC APM via `webrtc-audio-processing` como referência de qualidade para AEC3, NS e AGC2 | Sonora é a opção Rust a promover após validação de qualidade e estabilidade por alvo. [WebRTC APM](https://docs.rs/crate/webrtc-audio-processing/latest) · [Sonora](https://github.com/dignifiedquire/sonora) |
| Efeitos e composição de vídeo | `wgpu` + WGSL para composição e conversão. Para segmentação acelerada, `ort` com provider comprovado por alvo | `tract` é a referência Rust em CPU para modelos suportados. Use inferência em baixa resolução e mantenha a composição na GPU onde houver interop. [wgpu](https://github.com/gfx-rs/wgpu) · [ort](https://docs.rs/ort/) · [tract](https://github.com/sonos/tract) |
| Observabilidade | `tracing` e contadores da aplicação | Painel da reunião alimentado por snapshots agregados. [tracing](https://docs.rs/tracing/) |

### 2.3. Seleção do banco local

`infrastructure::local::database` preserva a porta usada pela aplicação e abre
um banco RocksDB isolado por conta. `RocksDatabase` converte os contratos de
domínio para o crate `superior-local-persistence`, que encapsula namespaces com
prefixos de chave, snapshots e batches. Leituras e transações bloqueantes executam fora da
thread GPUI; uma fila FIFO limitada serializa as escritas.

Não há change stream nem subscriptions de entidades do banco. A aplicação
atualiza seus read models a partir das respostas dos casos de uso e dos eventos
realtime. A notificação local de revisão que acorda unread, a conversa
selecionada e a paginação é o sinal pequeno que já existia na arquitetura LMDB.

Contas antigas `.ddb`, `.lmdb` ou `.db` são preservadas. O importador atual
converte DecentDB v17 para uma pasta `.rocksdb` separada; LMDB e `.db` ainda não
possuem importador e não são abertos por este build.

## 3. WebRTC nativo em Rust

### 3.1. rtc

A biblioteca `rtc`, do ecossistema webrtc-rs, fornece uma implementação do protocolo WebRTC em Rust, utilizando uma arquitetura Sans-I/O.

Repositório:

https://github.com/webrtc-rs/rtc

Características:

- Implementação nativa em Rust.
- Não depende de WebView.
- Não depende de Chromium.
- Não depende de JavaScript.
- Não depende de navegador.
- Arquitetura Sans-I/O.
- Possibilidade de integração com diferentes runtimes.
- Maior controle sobre transporte e execução.
- Suporte aos principais protocolos que compõem o WebRTC.

### 3.2. webrtc

O crate desktop usa a biblioteca `webrtc`, do mesmo ecossistema.

Repositório:

https://github.com/webrtc-rs/webrtc

Na versão selecionada, ela oferece a interface assíncrona `PeerConnection`, um driver de rede em background, ICE/TURN e tracks locais/remotas sobre o core Sans-I/O.

#### Transporte ativo

O desktop usa `webrtc` 0.21.4 com o runtime Tokio. Cada perna da reunião
possui um `PeerConnection` que controla sockets de mídia, timers, ICE,
TURN, DTLS, SRTP, RTP/RTCP e canais de dados. A aplicação conserva o
contrato do Teams para descoberta de relay, tradução SDP, callbacks,
seleção de fontes e controle de mídia. O Native Media Engine captura,
codifica, decodifica e reproduz mídia.

A saída de mídia codificada usa `TrackLocalStaticSample`. Na recepção, a
cadeia do driver inclui o interceptor de vídeo com prazos pelo relógio
local. O desktop continua montando unidades de acesso H.264 para o decoder
nativo. O desktop não depende nem importa `rtc`; o patch local mínimo em
`patches/webrtc` reexporta pela API assíncrona os tipos de configuração
necessários que o WebRTC.rs 0.21.4 não expõe. O núcleo continua sendo
dependência interna do WebRTC.rs.

[Auditoria da migração](../../../docs/diagnostics/webrtc-migration.md)

### 3.3. Qual utilizar?

| Característica | rtc | webrtc |
|---|---|---|
| Linguagem | Rust | Rust |
| WebView | Não | Não |
| Chromium | Não | Não |
| Nível de abstração | Mais baixo | Mais alto |
| Arquitetura Sans-I/O | Core | Camada assíncrona sobre o core |
| Controle do transporte | Maior | Driver gerencia sockets, ICE e timers |
| Integração com Tokio | Requer integração | Mais direta |
| Complexidade de implementação | Maior | Menor |
| Flexibilidade | Maior | Alta |

A escolha deve considerar:

- Maturidade da versão.
- Cobertura dos protocolos.
- Compatibilidade com o servidor remoto.
- Compatibilidade com o Microsoft Teams.
- Performance.
- Estabilidade.
- Suporte a codecs.
- Suporte a simulcast.
- Suporte a mecanismos de recuperação de pacotes.
- Suporte a controle de congestionamento.
- Manutenção futura.

O `rtc` é o core de protocolo Sans-I/O usado pelo `webrtc`. Nesta aplicação, o driver assíncrono de `webrtc` é a API de transporte e ciclo de vida da conexão.

Isso não significa que ele fornece automaticamente:

- Captura de câmera.
- Captura de microfone.
- Captura de tela.
- Renderização de vídeo.
- Reprodução de áudio.
- Codecs completos de áudio e vídeo.
- Processamento avançado de áudio.
- Segmentação de pessoas.
- Efeitos de vídeo.

Essas responsabilidades pertencem a `native-media-engine` e seus adaptadores hexagonais, além de codecs e processadores especializados. A divisão de responsabilidades aparece nas matrizes seguintes.

---

## 4. Matriz completa de funcionalidades

### 4.1. Dispositivos e captura multimídia

| Funcionalidade | Tecnologia | Implementação |
|---|---|---|
| Detecção de câmeras | `nokhwa` ou backend de câmera | Capacidade a validar por SO |
| Detecção de microfones | CPAL | Capacidade a validar por SO |
| Detecção de alto-falantes | CPAL | Capacidade a validar por SO |
| Hotplug de dispositivos | Eventos do SO e reconciliação do catálogo | Confirmar por backend |
| Seleção de dispositivos | CPAL, câmera e seletores do SO | Conforme o dispositivo |
| Captura de câmera | Bindings de AVFoundation, Media Foundation e V4L2 | `nokhwa` para preview portátil e fallback em CPU |
| Captura de microfone | CPAL input stream | Conforme o host |
| Captura de monitor | ScreenCaptureKit / WGC / portal ScreenCast | Conforme versão e compositor |
| Captura de janela | ScreenCaptureKit / WGC / portal ScreenCast | Confirmar suporte a janelas |
| Preview de câmera | Elemento de vídeo GPUI | RenderImage ou superfície compatível |
| Renderização de vídeo remoto | Elemento de vídeo GPUI | Último frame por stream visível |
| Reprodução de áudio remoto | CPAL output stream | Mixer e resampling no pipeline |
| Reprodução de arquivos de vídeo | Demux, decoders e apresentação GPUI | Conforme formato do arquivo |
| Reprodução de arquivos de áudio | Symphonia e CPAL | Conforme formato do arquivo |
| Controle de volume | Mixer Rust sobre PCM | Ganho local e por participante |
| Gravação local | WAV com `hound` ou containers via muxer especializado | Integração separada da chamada |
| Permissões de dispositivos | Permissões, seletores e notificações do SO | Varia por backend |
| Captura de áudio do sistema | APIs específicas do SO | Complementar |
| Monitoramento do microfone | CPAL input stream + RMS/dBFS | Implementação simples |
| Resolução da câmera | Configuração negociada no backend de câmera | Confirmar no dispositivo |
| FPS da câmera | Configuração negociada no backend de câmera | Confirmar no dispositivo |
| Seleção de formato de vídeo | Configuração negociada no backend de câmera | Confirmar no dispositivo |
| Detecção de dispositivos removidos | Eventos do SO e erro de stream | Confirmar por backend |
| Reconexão de dispositivos | Eventos nativos, CPAL e controlador de sessão | Recuperação limitada e explícita |
| Alteração de dispositivos durante reunião | Eventos nativos, CPAL e controlador de sessão | Recuperação limitada e explícita |
| Captura de fotografias | Salvar frame da câmera via `image` | Modo de foto próprio depende do backend |

Os adaptadores fornecem frames com tipo, stride, timestamps e informações de cor.
CPAL gera e consome PCM em callbacks com buffers previamente alocados.

Não deve existir necessidade de gravar arquivos intermediários para
realizar processamento ou transmissão multimídia.

---

#### Matriz de captura por SO e disponibilidade de recursos

A tabela descreve os backends propostos. A cobertura depende de versão do SO, driver, permissões e, no Linux, compositor e portal instalados.

| Função | macOS | Windows | Linux | Fontes |
| --- | --- | --- | --- | --- |
| Microfone e saída PCM | CPAL via CoreAudio | CPAL via WASAPI | CPAL via ALSA no build atual. Validar roteamento pelo servidor de áudio da distribuição | [CPAL 0.17.3](https://docs.rs/crate/cpal/0.17.3) |
| Câmera e capacidades | `objc2-av-foundation` com `AVCaptureVideoDataOutput` | `windows` com Media Foundation Source Reader | `v4l` com V4L2. Em ambiente isolado, avaliar portal Camera + PipeWire. | [AVFoundation](https://docs.rs/objc2-av-foundation/) · [Media Foundation Source Reader](https://learn.microsoft.com/en-us/windows/win32/medfound/source-reader) · [v4l](https://docs.rs/v4l/) · [Portal Camera](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Camera.html) |
| Monitor e janela | `objc2-screen-capture-kit` com `SCStream`, `SCContentFilter` e seletor do sistema onde disponível | Windows Graphics Capture via `windows` para picker e superfícies D3D11. Use `windows-capture` se o wrapper expuser o formato, a textura e o ciclo de vida exigidos. | Wayland com XDG Desktop Portal ScreenCast e PipeWire. | [Bindings Apple](https://docs.rs/objc2-screen-capture-kit/) · [windows-capture](https://github.com/NiiightmareXD/windows-capture) · [ashpd](https://docs.rs/ashpd/latest/ashpd/desktop/screencast/) · [pipewire](https://pipewire.pages.freedesktop.org/pipewire-rs/pipewire/) |
| Áudio do sistema | Saída de áudio do ScreenCaptureKit quando a versão e a fonte permitirem | Loopback WASAPI por endpoint. Captura por processo é uma capacidade separada a confirmar. | Monitor de saída ou stream de áudio dedicado no PipeWire nativo, sujeito a permissões e política da sessão. | [ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit) · [WASAPI loopback](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording) · [PipeWire](https://pipewire.pages.freedesktop.org/pipewire-rs/pipewire/) |

- Enumere dispositivos, formatos, taxas e canais suportados. Use identificadores fornecidos pelo backend onde forem estáveis. Trate troca do dispositivo padrão, hotplug, desconexão, revogação de permissões e recuperação. Use notificações do SO quando disponíveis e sondagem limitada quando necessário.
- Em câmera, negocie resolução, FPS e pixel format antes de iniciar a captura. Documente a necessidade de decodificar MJPEG quando o dispositivo só oferecer o modo desejado em formato comprimido. Tire fotos a partir do frame da câmera se a qualidade for suficiente. Captura de foto em resolução dedicada depende do backend.
- No Wayland, siga a seleção do portal, mantenha a sessão e abra a conexão PipeWire pelo descritor retornado. Consuma somente os nós concedidos. Negocie DMA-BUF quando o consumidor puder importar o formato e o modificador. Mantenha memória compartilhada mapeável em CPU como fallback por compositor e driver. Compartilhamento de janela depende dos tipos de fonte anunciados pelo portal. [Protocolo ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)
- `scap` é um candidato para encurtar o protótipo. A revisão consultada integra APIs do sistema, incluindo PipeWire no Linux, mas ainda exige prova de seleção de janela, cancelamento, formatos e entrega de superfícies em cada plataforma. No macOS, prefira `objc2-screen-capture-kit` ao crate de nome parecido `screencapturekit` cuja implementação consultada usa um bridge Swift. [Cargo.toml do scap](https://github.com/CapSoftware/scap/blob/main/Cargo.toml) · [Bridge do screencapturekit-rs](https://github.com/doom-fish/screencapturekit-rs/tree/main/swift-bridge)

### 4.2. Processamento de vídeo e efeitos

| Funcionalidade | Tecnologia |
|---|---|
| Segmentação de pessoas | Modelo ONNX com `tract` ou `ort` |
| Detecção de rosto | Modelo ONNX com `tract` ou `ort` |
| Desfoque de fundo | `tract` ou `ort` + `wgpu` |
| Substituição de fundo | `tract` ou `ort` + `wgpu` |
| Ajuste de luminosidade | wgpu |
| Ajuste de contraste | wgpu |
| Ajuste de saturação | wgpu |
| Correção de cores | wgpu |
| Espelhamento de câmera | Transformações GPUI na prévia ou `wgpu` no frame processado |
| Rotação de vídeo | Transformações GPUI na prévia ou `wgpu` no frame processado |
| Redimensionamento de vídeo | `wgpu` ou conversor CPU conforme o formato |
| Composição de imagens | wgpu |
| Marca d'água | wgpu |
| Filtros personalizados | wgpu |
| Remoção de fundo | `tract` ou `ort` + `wgpu` |
| Composição de fundo virtual | `tract` ou `ort` + `wgpu` |
| Conversão RGB, NV12 e YUV | `yuv` na CPU ou `wgpu` na GPU |
| Encoding H.264 | VideoToolbox / Media Foundation / VA-API, com OpenH264 de referência em software |
| Decoding H.264 | VideoToolbox / Media Foundation / VA-API, com fallback OpenH264 por perfil suportado |
| Encoding VP8 | Binding para `libvpx`, se negociado |
| Decoding VP8 | Binding para `libvpx`, se negociado |
| Encoding VP9 | Binding para `libvpx`, se negociado |
| Decoding VP9 | Binding para `libvpx`, se negociado |
| Encoding AV1 | `rav1e`, sujeito a latência de tempo real |
| Decoding AV1 | `rav1d` ou decoder nativo quando disponível |
| Encoding acelerado por hardware | VideoToolbox e Media Foundation via bindings do SO. No Linux, VA-API via `libavcodec` |
| Decoding acelerado por hardware | VideoToolbox e Media Foundation via bindings do SO. No Linux, VA-API via `libavcodec` |

IMPORTANTE:

`tract` (ou ONNX Runtime via `ort`) e `wgpu` fornecem a infraestrutura necessária para implementar
esses efeitos.

Eles não entregam automaticamente todos os efeitos prontos.

Será necessário:

- Selecionar modelos de segmentação adequados.
- Implementar o pipeline de inferência.
- Implementar shaders.
- Implementar composição de frames.
- Gerenciar buffers e texturas.
- Evitar transferências desnecessárias entre CPU e GPU.
- Garantir que o frame transmitido seja equivalente ao preview local.

A detecção de rosto e a segmentação de pessoas também dependem dos modelos
específicos utilizados, e da cobertura dos operadores no runtime selecionado.

---

### 4.3. Processamento de áudio

| Funcionalidade | Tecnologia |
|---|---|
| Captura de áudio | CPAL input stream |
| Reprodução de áudio | CPAL output stream |
| Cancelamento de eco (AEC3) | WebRTC APM / Sonora |
| Supressão de ruído (NS) | WebRTC APM / Sonora |
| Controle automático de ganho (AGC2) | WebRTC APM / Sonora |
| Filtro passa-altas | WebRTC APM / Sonora |
| Detecção de atividade de voz | VAD dedicado |
| Detecção de silêncio | PCM + VAD |
| Encoding Opus | `libopus` via `opus`, com `ruopus` em avaliação |
| Decoding Opus | `libopus` via `opus`, com `ruopus` em avaliação |
| Resampling | `rubato` |
| Mixing de áudio | Camada de integração ou biblioteca especializada |
| Indicador de volume | RMS / dBFS |
| Mute / Unmute | Controle de envio PCM e estado da track RTC |
| Sincronização de áudio e vídeo | Pipeline RTC + timestamps |
| Captura de áudio do sistema | APIs específicas do SO |
| Seleção de microfone | CPAL |
| Seleção de dispositivo de saída | CPAL |
| Detecção de clipping | Análise PCM |
| Ajuste de volume | Mixer de áudio e processamento PCM |

#### Processamento de voz e maturidade

Use WebRTC APM via `webrtc-audio-processing` como referência de qualidade para cancelamento de eco, supressão de ruído, ganho automático e passa-altas. Valide o build e o empacotamento do binding nas toolchains macOS, Windows e Linux antes da distribuição. AEC depende do áudio efetivamente reproduzido, com atraso e ganho alinhados à captura. [WebRTC APM](https://docs.rs/crate/webrtc-audio-processing/latest) · [Build do binding](https://docs.rs/crate/webrtc-audio-processing-sys/latest)

Sonora é a implementação Rust candidata a assumir o mesmo contrato. Compare eco residual, fala simultânea, qualidade de voz, custo por bloco, hotplug e chamadas longas por SO. Execute o DSP em CPU fora do callback CPAL, com buffers pré-alocados. Blocos PCM pequenos e prazos de tempo real favorecem esse caminho sem trânsito pela GPU. [Sonora](https://github.com/dignifiedquire/sonora)

---

### 4.4. Comunicação em tempo real

| Funcionalidade | Tecnologia |
|---|---|
| WebRTC PeerConnection | `webrtc` |
| SDP Offer / Answer | `webrtc` + transformação Teams |
| ICE, STUN e TURN | Driver `webrtc` + credenciais Teams |
| DTLS, SRTP e SRTCP | `webrtc` |
| RTP, RTCP e SCTP | `webrtc` |
| Data Channels | API `webrtc` |
| NACK, TWCC e interceptors | Core `rtc`, dirigido pelo `webrtc` |
| Estatísticas de conexão | `webrtc`, conforme as estatísticas expostas |
| Simulcast e adaptação de bitrate | `webrtc` + pipeline de encoding do media engine |
| Renegociação de conexão | API `webrtc` + coordenador da reunião |
| Packetização RTP | Tracks locais `webrtc` |
| Depacketização RTP | Tracks remotas `webrtc` + decoder do media engine |
| Captura, codificação e reprodução | Portas e adaptadores `native-media-engine` |
| Sinalização | WebSocket / protocolo existente |
| Reconexão de reuniões | Camada de orquestração |
| Gerenciamento de participantes | Meeting Controller |
| Gerenciamento de tracks | rtc + Meeting Controller |
| Múltiplos streams de vídeo | rtc + pipeline de decoding |
| Compartilhamento de tela | Adaptador de captura da plataforma + rtc |
| Compartilhamento de janela | Adaptador de captura da plataforma + rtc |

A cobertura de cada funcionalidade deve ser validada na versão exata do
`webrtc` e dos adaptadores `native-media-engine` selecionados.

Não assumir que a simples presença de uma API significa que todo o
comportamento está implementado ou está pronto para produção.

Registrar um codec no rtc não significa que a biblioteca implementa
o encoder e decoder desse codec.

Use `libopus` via `opus` como referência de interoperabilidade e H.264 de hardware com fallback OpenH264. `ruopus` passa pelo mesmo contrato de Opus. FFmpeg cobre VA-API via `libavcodec` no Linux e pode preencher lacunas de formatos em um adaptador opcional.

---

### 4.5. Interface gráfica e renderização de conteúdo

| Funcionalidade | Tecnologia |
|---|---|
| Renderização de interface | GPUI |
| Componentes declarativos | Rust |
| Animações | GPUI |
| Popovers | Componentes GPUI |
| Tooltips | Componentes GPUI |
| Menus contextuais | Componentes GPUI |
| Virtualização de mensagens | Listas GPUI com IDs estáveis, altura variável e âncora preservada |
| Renderização de imagens | Assets e imagens GPUI |
| GIFs animados | Decodificador de GIF e temporização de frames |
| Pausar e retomar GIFs | Decodificador de GIF e temporização de frames |
| Preview de imagens | GPUI |
| Zoom e pan de imagens | GPUI |
| Renderização de SVG | SVG GPUI / `resvg` |
| Preview de PDF | `hayro` e preview GPUI |
| Renderização de vídeos | Elemento GPUI que recebe frames decodificados |
| Reprodução de áudio | CPAL e Symphonia para arquivos |
| Reprodução de vídeos | Demux, decoders e apresentação GPUI |
| Renderização de texto formatado | Runs de texto GPUI a partir do modelo de mensagem |
| Syntax highlighting | `syntect` por meio do realce Rust já usado no baseline |
| Temas claro e escuro | Tema semântico GPUI |
| Drag and drop | GPUI |
| Clipboard | Clipboard GPUI e tipos suportados pelo SO |
| Notificações nativas | Notificações do SO por adaptador Rust |
| Janelas independentes | Janelas GPUI |
| Grid de participantes | GPUI |
| Picture-in-Picture | Janela GPUI auxiliar e política de plataforma |
| Atalhos de teclado | GPUI |
| Acessibilidade | Árvore de acessibilidade, foco e ações GPUI; validar por SO |

A interface GPUI segue os requisitos e critérios definidos neste documento e no próprio crate.

A ausência de WebView não autoriza simplificar a experiência visual
ou os comportamentos da interface.

#### Estado visual, janelas e idiomas

| Função | Implementação |
| --- | --- |
| Chat, equipes, calendário, pesquisa e configurações | Views GPUI e componentes reutilizáveis. Preserve seleção, âncora de rolagem, carregamento de páginas e altura variável de mensagens. |
| Interação e acessibilidade | Ações e atalhos com contexto, foco restaurado ao fechar diálogos, navegação por teclado, papel e nome acessíveis. Valide leitores de tela na revisão GPUI escolhida. [GPUI](https://gpui.rs/examples/) |
| Temas, idiomas e janelas | Portar tokens semânticos e preferências da referência. Manter escuro, claro, clássico, alto contraste e automático, e catálogos `pt-BR`, `es`, `en-US`, `fr`. Compartilhar preferências entre splash, janela principal, pré-ingresso e reunião. |
| Imagem, SVG e GIF | Assets GPUI e `image` para formatos raster e GIF. Use o suporte SVG da revisão GPUI ou `resvg` para rasterização complementar. Limite cache e pause animações fora da área visível. [image](https://docs.rs/image/) · [resvg](https://docs.rs/resvg/) |
| Conteúdo rico, código e PDF | Adaptar o modelo Rust de mensagens para texto estilizado em GPUI e reaproveitar o realce de sintaxe deste crate. Avaliar `hayro` para rasterizar páginas de PDF em workers, com limite por zoom e documento. Abrir externamente quando faltar cobertura. [hayro](https://docs.rs/hayro/) |
| Janelas auxiliares, área de transferência e notificações | APIs GPUI e adaptadores nativos onde necessário. Validar drag and drop, diálogos e janelas independentes por sistema. Picture-in-Picture fica condicionado ao suporte de janela do sistema e da revisão do GPUI. |

---

## 5. Arquitetura de alto nível

```mermaid
flowchart TD
    UI["Presentation Layer<br/>GPUI e Rust"]

    UI --> BRIDGE["Estado e eventos tipados Rust"]

    BRIDGE <--> CORE["Rust Application Core"]

    CORE --> CHAT["Chat Services"]
    CORE --> CALENDAR["Calendar Services"]
    CORE --> AUTH["Authentication"]
    CORE --> STORAGE["Storage / Cache"]
    CORE --> SYNC["Synchronization"]
    CORE --> MEETING["Meeting Controller"]

    MEETING --> SIGNALING["Signaling Client"]
    MEETING --> ORCHESTRATION["Media Orchestration Layer"]

    subgraph MEDIA["Media Integration"]
        ORCHESTRATION --> MEDIA_IO["CPAL, nokhwa e captura do SO"]

        MEDIA_IO --> CAMERA["Camera"]
        MEDIA_IO --> MIC["Microphone"]
        MEDIA_IO --> SCREEN["Screen Capture"]
        MEDIA_IO --> WINDOW["Window Capture"]
        MEDIA_IO --> SPEAKER["Audio Playback"]
        MEDIA_IO --> VIDEO["Video Rendering"]

        ORCHESTRATION --> VIDEO_PROCESSING["Video Processing"]
        ORCHESTRATION --> AUDIO_PROCESSING["Audio Processing"]

        VIDEO_PROCESSING --> ONNX["Inferência ONNX (tract ou ort)"]
        VIDEO_PROCESSING --> WGPU["wgpu"]
        VIDEO_PROCESSING --> YUV["libyuv - opcional"]

        AUDIO_PROCESSING --> APM["WebRTC APM / Sonora"]

        VIDEO_PROCESSING --> VIDEO_CODEC["H.264 nativo ou OpenH264"]
        AUDIO_PROCESSING --> AUDIO_CODEC["libopus via opus"]

        VIDEO_CODEC <--> RTC["WebRTC.rs"]
        AUDIO_CODEC <--> RTC
    end

    RTC <--> SERVER["Remote Server / SFU"]
    SIGNALING <--> SERVER
```

---

## 6. Arquitetura em camadas

### 6.1. Presentation Layer

Tecnologias:

- GPUI.
- Views e componentes escritos em Rust.
- Componentes GPUI.
- Layout GPUI.
- Renderer GPU do GPUI.

Responsabilidades:

- Interface gráfica.
- Chat.
- Conversas.
- Calendário.
- Reuniões.
- Configurações.
- Notificações.
- Previewers.
- Grid de participantes.
- Controles de áudio.
- Controles de vídeo.
- Compartilhamento de tela.
- Seleção de dispositivos.
- Animações.
- Estados visuais.
- Menus contextuais.
- Popovers.
- Interações do usuário.

Os seguintes trabalhos executam fora da camada de apresentação:

- Processamento de frames.
- Encoding de vídeo.
- Decoding de vídeo.
- Processamento PCM.
- Comunicação WebRTC de baixo nível.
- Execução de inferência de modelos.
- Operações pesadas de CPU.
- Processamento contínuo de mídia.

---

### 6.2. Integração Rust e GPUI

O core e a apresentação se comunicam por tipos Rust. Use estados de tela, intenções e eventos com dono e ciclo de vida explícitos.

- Views `Render`, entidades GPUI, ações com contexto e observação seletiva de estado.
- Entidades e janelas administram layout, foco e estado de apresentação.
- Casos de uso validam intenções, atualizam modelos e coordenam serviços.
- Workers executam I/O e processamento. Atualizações de entidades voltam ao contexto GPUI adequado.
- IDs e gerações de sessão impedem que resultados antigos sejam aplicados em outra conta, janela ou conversa.
- Tipos de domínio fluem entre as camadas sem serializar modelos para uma ponte de UI.
- Compartilhe frames, PCM e superfícies por referências com vida útil clara e filas limitadas.
- Concentre FFI em adaptadores de plataforma ou codecs. Valide propriedade, stride, tamanho e regras de thread ao cruzar a fronteira nativa.

As janelas são consumidoras de estado. O controlador permanece responsável pelos dispositivos e pela conexão de reunião.

[Documentação GPUI](https://gpui.rs/examples/)

### 6.3. Application Core

Tecnologias:

- Rust.
- Tokio.
- Serde.
- Reqwest.
- RocksDB embarcado atrás do adapter local; o banco não coordena eventos da aplicação.
- Tokio Tungstenite para WebSocket.
- Tracing.

Responsabilidades:

- Autenticação.
- Gerenciamento de sessão.
- Chat.
- Conversas.
- Calendário.
- Reuniões.
- Gerenciamento de participantes.
- Sincronização.
- Cache.
- Persistência.
- Gerenciamento de estado.
- Comunicação HTTP.
- Comunicação WebSocket.
- Eventos.
- Reconexão.
- Notificações.
- Regras de negócio.

---

### 6.4. Media Orchestration Layer

Esta camada integra bibliotecas e APIs de mídia e coordena o ciclo de vida de cada sessão. Os adaptadores possuem os recursos de captura, DSP, codecs, transporte e apresentação.

Responsabilidades:

- Inicializar capturas.
- Encerrar capturas.
- Selecionar dispositivos.
- Coordenar troca de dispositivos.
- Encaminhar frames.
- Encaminhar buffers PCM.
- Coordenar processamento de áudio.
- Coordenar processamento de vídeo.
- Coordenar encoding e decoding.
- Gerenciar tracks WebRTC.
- Gerenciar timestamps.
- Coordenar sincronização.
- Encaminhar eventos de erro.
- Monitorar qualidade.
- Adaptar bitrate.
- Coordenar reconexões.
- Gerenciar recursos.
- Implementar backpressure.
- Evitar crescimento ilimitado de filas.

Não deve implementar manualmente:

- Codecs de áudio.
- Codecs de vídeo.
- Protocolos WebRTC.
- DTLS.
- SRTP.
- ICE.
- STUN.
- TURN.
- Captura de câmera já disponível em `nokhwa` ou nas APIs do SO.
- Captura de microfone já disponível em CPAL.
- Compositor de interface próprio quando os elementos GPUI atendem à apresentação.
- Cancelamento de eco do zero.
- Algoritmos de supressão de ruído do zero.
- Inferência neural do zero.

---

## 7. Arquitetura de captura multimídia

```mermaid
flowchart LR
    subgraph DEVICES["Dispositivos"]
        CAMERA["Camera"]
        MICROPHONE["Microphone"]
        SCREEN["Monitor"]
        WINDOW["Window"]
    end

    subgraph MEDIA_IO["CPAL, nokhwa e captura do SO"]
        CAMERA_API["nokhwa / câmera nativa"]
        AUDIO_SOURCE["CPAL input stream"]
        SCREEN_CAPTURE["Backend nativo de monitor"]
        WINDOW_CAPTURE["Backend nativo de janela"]
        VIDEO_SINK["Entrega de frames por handle"]
    end

    CAMERA --> CAMERA_API
    MICROPHONE --> AUDIO_SOURCE
    SCREEN --> SCREEN_CAPTURE
    WINDOW --> WINDOW_CAPTURE

    CAMERA_API --> VIDEO_SINK
    SCREEN_CAPTURE --> VIDEO_SINK
    WINDOW_CAPTURE --> VIDEO_SINK

    VIDEO_SINK --> VIDEO_PIPELINE["Video Pipeline"]
    AUDIO_SOURCE --> AUDIO_PIPELINE["Audio Pipeline"]

    VIDEO_PIPELINE --> RTC["WebRTC.rs"]
    AUDIO_PIPELINE --> RTC
```

Cada fonte de captura deve possuir sua própria sessão e ciclo de vida
quando necessário.

A arquitetura deve permitir:

- Câmera e compartilhamento de tela simultâneos.
- Alteração de câmera durante reuniões.
- Alteração de microfone durante reuniões.
- Alteração de dispositivo de saída.
- Alteração de resolução e FPS.
- Interrupção de captura.
- Reconexão de dispositivos.
- Recuperação após falhas.
- Liberação correta de recursos.
- Captura de múltiplas fontes quando suportada.

---

## 8. Pipeline de envio de vídeo

```mermaid
flowchart TD
    CAPTURE["nokhwa / câmera nativa / Backend nativo de monitor / Backend nativo de janela"]

    CAPTURE --> SINK["Entrega de frames por handle"]

    SINK --> FRAME["VideoFrame com timestamp e storage"]

    FRAME --> EFFECTS{"Efeitos ativados?"}

    EFFECTS -->|Sim| INFERENCE["Inferência ONNX (tract ou ort)"]
    EFFECTS -->|Não| RAW["Frame original"]

    INFERENCE --> MASK["Segmentation Mask"]
    MASK --> GPU["wgpu / GPU Processing"]
    FRAME --> GPU

    GPU --> PROCESSED["Processed Frame"]
    RAW --> PROCESSED

    PROCESSED --> PREVIEW["Local Preview"]
    PROCESSED --> ENCODER["Encoder da track (H.264 inicial)"]

    PREVIEW --> GPUI_VIDEO["Elemento de vídeo GPUI"]

    ENCODER --> BITSTREAM["Encoded Video"]

    BITSTREAM --> RTC["rtc / WebRTC"]

    RTC --> RTP["RTP Packetization"]
    RTP --> TRANSPORT["SRTP / Transport"]

    TRANSPORT --> SERVER["Remote Server / SFU"]
```

### Responsabilidades do pipeline

1. Capturar o frame usando o backend da câmera ou da fonte de compartilhamento.
2. Receber o frame em um adapter com ownership, timestamps e capacidades declaradas.
3. Preservar timestamps e formato original.
4. Executar inferência quando necessário.
5. Gerar máscara de segmentação.
6. Aplicar efeitos utilizando GPU.
7. Produzir o frame final.
8. Encaminhar o frame para o preview local.
9. Encaminhar o frame para o encoder.
10. Realizar encoding.
11. Encaminhar os dados codificados ao rtc.
12. Transmitir ao servidor remoto.

#### Regra fundamental

O preview local deve receber o mesmo conteúdo processado que será
transmitido aos demais participantes, exceto ajustes exclusivamente
visuais e intencionais, como espelhamento local.

Aplique os efeitos de chamada antes da bifurcação entre preview e encoder. Reserve transformações locais para a apresentação.

---

#### Seleção detalhada de codecs e efeitos

| Necessidade | Caminho proposto | Fontes |
| --- | --- | --- |
| H.264 por software | Usar `openh264`, binding do codec C++ da Cisco, como primeira referência funcional. Confirmar perfil e nível negociados, SPS/PPS, Annex B e compatibilidade entre o output do encoder e a packetização RTP. | [openh264](https://docs.rs/openh264/) · [Cisco OpenH264](https://github.com/cisco/openh264) |
| H.264 por hardware | VideoToolbox, Media Foundation e VA-API via `libavcodec`. Preserve as superfícies do codec até o consumidor e valide perfil e aceleração efetivos. | [VideoToolbox](https://docs.rs/objc2-video-toolbox/) · [Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) · [FFmpeg HWContext](https://ffmpeg.org/doxygen/trunk/hwcontext_8h.html) |
| VP8 e VP9 | Se a negociação exigir, avaliar `libvpx` com binding Rust ou via `ffmpeg-next`. | [libvpx](https://github.com/webmproject/libvpx) · [ffmpeg-next](https://docs.rs/ffmpeg-next/) |
| AV1 | Avaliar `rav1e` como encoder e `rav1d` como decoder, ambos implementados em Rust com possíveis otimizações em assembly. Medir tempo real e cobertura da plataforma antes de anunciar o codec. | [rav1e](https://github.com/xiph/rav1e) · [rav1d](https://github.com/memorysafety/rav1d) |
| Conversão e escala | Preservar NV12/I420 no caminho de mídia quando aceito. Fazer conversão em shaders WGSL quando a superfície já estiver na GPU. Na CPU, avaliar `yuv` para conversões de formato e medir antes de introduzir outro binding. | [wgpu](https://github.com/gfx-rs/wgpu) · [yuv](https://docs.rs/yuv/) |
| Efeitos visuais | Priorizar `wgpu` para composição. Comparar `ort` acelerado com `tract` em CPU no modelo escolhido e medir o custo de integrar suas entradas e saídas ao pipeline. | [wgpu](https://github.com/gfx-rs/wgpu) · [ort](https://docs.rs/ort/) · [tract](https://github.com/sonos/tract) |

## 9. Pipeline de recebimento de vídeo

```mermaid
flowchart TD
    SERVER["Remote Server / SFU"]

    SERVER --> RTC["rtc / WebRTC"]

    RTC --> SRTP["SRTP Processing"]

    SRTP --> RTP["RTP Processing"]

    RTP --> BUFFER["Jitter Buffer / Reordering"]

    BUFFER --> DEPACKETIZER["Depacketization"]

    DEPACKETIZER --> BITSTREAM["Encoded Video Frame"]

    BITSTREAM --> DECODER["Decoder da track negociada"]

    DECODER --> HARDWARE{"Hardware acceleration available?"}

    HARDWARE -->|Sim| GPU_FRAME["Hardware-backed Frame"]
    HARDWARE -->|Não| CPU_FRAME["Software-decoded Frame"]

    GPU_FRAME --> FRAME_HANDLE["VideoFrame com timestamp e storage"]
    CPU_FRAME --> FRAME_HANDLE

    FRAME_HANDLE --> SINK["Entrega de frames por handle"]

    SINK --> OUTPUT["Elemento de vídeo GPUI"]

    OUTPUT --> GRID["Participant Video Grid"]
```

O pipeline deve:

- Suportar múltiplos participantes.
- Evitar decoding de vídeos desnecessários.
- Priorizar participantes visíveis.
- Aproveitar decoding por hardware.
- Gerenciar filas limitadas.
- Descartar frames atrasados quando necessário.
- Solicitar keyframes após perdas quando apropriado.
- Recuperar-se de erros de decoding.
- Manter sincronização audiovisual.
- Evitar crescimento ilimitado do consumo de memória.

A importação direta de superfícies de hardware no GPUI depende do renderer e da API de plataforma. Use o caminho de CPU como referência medível durante a validação.

---

### Entrega de frames ao GPUI

- **macOS.** O GPUI 0.2.2 expõe `Window::paint_surface` no macOS. O renderer Metal dessa versão espera NV12 full range em `CVPixelBuffer` e importa os planos com `CVMetalTextureCache`. Prove esse caminho com câmera e decoder, conferindo formato, matriz de cor, faixa e tempo de retenção. Para BGRA ou NV12 video range, negocie o formato aceito ou faça conversão explícita na GPU antes da apresentação. [Window](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/crates/gpui/src/window.rs) · [Renderer Metal](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/crates/gpui/src/platform/mac/metal_renderer.rs)
- **Windows e Linux.** O GPUI 0.2.2 usa D3D11 no Windows e Blade no Linux. Para apresentar texturas externas, valide um ponto de integração no renderer ou uma revisão do GPUI que exponha o recurso. No Windows, conecte primeiro captura, conversão e codec pelo caminho D3D11. Efeitos `wgpu` via DX12 exigem interoperabilidade explícita entre D3D11 e D3D12 e podem requerer uma cópia GPU→GPU. No Linux, teste DMA-BUF com o dispositivo Vulkan real do renderer e os modificadores anunciados pelo produtor. [GPUI 0.2.2](https://docs.rs/crate/gpui/0.2.2) · [Backends wgpu](https://docs.rs/wgpu/latest/wgpu/enum.Backend.html) · [Compartilhamento Direct3D](https://learn.microsoft.com/en-us/windows/win32/direct3d12/shared-heaps) · [PipeWire DMA-BUF](https://docs.pipewire.org/1.4/page_dma_buf.html)
- **Fallback portátil.** Converta o último frame para o formato aceito por `RenderImage` fora da thread de UI e apresente pelo GPUI. Controle descarte e reuso no atlas. Registre o upload e qualquer leitura de volta para CPU. O encoder pode continuar usando sua superfície nativa quando apenas a prévia exigir fallback. [GPUI Window 0.2.2](https://docs.rs/gpui/0.2.2/gpui/struct.Window.html)

---

## 10. Pipeline de envio de áudio

```mermaid
flowchart TD
    MICROPHONE["Microphone"]

    MICROPHONE --> SOURCE["CPAL input stream"]

    SOURCE --> PCM["Raw PCM"]

    PCM --> RESAMPLE["Resampling / Channel Conversion"]

    RESAMPLE --> AUDIO_FRAME["Audio Frame"]

    AUDIO_FRAME --> APM["WebRTC APM / Sonora"]

    APM --> AEC["Echo Cancellation"]
    AEC --> NS["Noise Suppression"]
    NS --> AGC["Automatic Gain Control"]

    AGC --> PROCESSED["Processed PCM"]

    PROCESSED --> VAD["Voice Activity Detection"]
    PROCESSED --> METER["Volume Meter / RMS"]

    PROCESSED --> ENCODER["Encoder Opus (libopus via opus)"]

    ENCODER --> RTC["WebRTC.rs"]

    RTC --> SERVER["Remote Server / SFU"]
```

A ordem exata de processamento deve respeitar a API e os mecanismos
internos da biblioteca de processamento de áudio selecionada.

O encoder não deve depender exclusivamente de uma classificação VAD
para funcionar. DTX e políticas de silêncio devem ser integrados de
acordo com o codec e o protocolo.

---

### Controle do processamento de voz

- Callbacks CPAL movem PCM por buffers SPSC previamente alocados. CPU intensiva, alocação, logging e espera pertencem aos workers. Use `rubato` para casar taxas locais e compensar desvio entre relógios quando necessário. Preserve timestamps monotônicos e meça underrun, overrun e ocupação.
- O caminho de voz agrupa PCM em blocos de 10 ms para o APM e agrega a duração negociada para Opus. Passe ao AEC uma referência alinhada ao áudio entregue ao dispositivo de saída, levando em conta latência e ganho. Avalie eco residual, fala simultânea, latência e clipping. Medidor RMS/dBFS e VAD alimentam a apresentação e o indicador de voz sem controlar sozinhos a transmissão. [Sonora](https://docs.rs/sonora/) · [rubato](https://docs.rs/rubato/)
- Use `libopus` via `opus` como referência para encoder e decoder. Compare `ruopus` em interoperabilidade, custo, PLC, FEC, DTX e bitrate sob perda e jitter. O mixer aplica volume local por participante e limita clipping. O jitter buffer e o decoder definem se há tempo para recuperar o pacote antes da reprodução. [opus](https://docs.rs/opus/) · [ruopus](https://docs.rs/ruopus/) · [libopus](https://opus-codec.org/)
- Mute precisa controlar o envio de PCM e o estado sinalizado da track. Enquanto o microfone estiver em uso, trate troca de dispositivo e renegociação de formato sem duplicar streams. Mantenha áudio compartilhado em uma fonte separada, sem misturá-lo implicitamente ao microfone ou retransmitir a própria reunião.
- Para áudio espacial, preserve a saída estéreo do mixer. Avalie espacialização somente se houver um requisito de produto e confirme como a posição dos participantes se relaciona com a mixagem entregue pelo serviço.

## 11. Pipeline de recebimento de áudio

```mermaid
flowchart TD
    SERVER["Remote Server / SFU"]

    SERVER --> RTC["WebRTC.rs"]

    RTC --> RTP["RTP Audio Packets"]

    RTP --> BUFFER["Audio Jitter Buffer"]

    BUFFER --> DECODER["Decoder Opus (libopus via opus)"]

    DECODER --> PCM["Decoded PCM"]

    PCM --> RESAMPLE["Resampling"]

    RESAMPLE --> MIXER["Audio Mixer"]

    MIXER --> VOLUME["Volume Control"]

    VOLUME --> SINK["CPAL output stream"]

    SINK --> SPEAKERS["Speakers / Headphones"]

    VOLUME --> REFERENCE["AEC Render Reference"]

    REFERENCE --> APM["WebRTC APM / Sonora"]
```

O áudio remoto reproduzido deve alimentar a referência do cancelamento
de eco.

Isso permite que o processamento de áudio identifique e remova do
microfone sons provenientes dos próprios alto-falantes.

O alinhamento temporal entre a referência de reprodução e a captura
do microfone é fundamental para a qualidade do cancelamento de eco.

---

### Reprodução de arquivos e gravação

Para áudio de arquivos, use `symphonia` para decodificação dos formatos cobertos e CPAL para saída. `rodio` pode simplificar sons da aplicação, fora do caminho crítico de voz. Para vídeo de anexos, use demux e decoders disponíveis pelos backends escolhidos. `ffmpeg-next` com `libavformat` e `libavcodec` é uma opção de cobertura quando formatos ou busca temporal justificarem. Reuse o compositor GPUI e sincronize por timestamp. Suporte inicial a arquivos pode ser restrito aos formatos exercitados. [Symphonia](https://docs.rs/symphonia/) · [Rodio](https://docs.rs/rodio/) · [ffmpeg-next](https://docs.rs/ffmpeg-next/)

Gravação local usa um consumidor separado que recebe frames/PCM ou pacotes codificados e os entrega a um muxer compatível. `hound` atende WAV para diagnósticos ou áudio simples. Para vídeo e áudio juntos, avalie muxing via `libavformat` quando o recurso entrar no escopo. Trate gravação local e gravação da reunião no serviço como operações distintas, com sinalização e permissões próprias. [hound](https://docs.rs/hound/) · [FFmpeg](https://ffmpeg.org/libavformat.html)

## 12. Pipeline de compartilhamento de tela

```mermaid
flowchart TD
    USER["User selects monitor or window"]

    USER --> SOURCE{"Capture Source"}

    SOURCE -->|Monitor| SCREEN["Backend nativo de monitor"]
    SOURCE -->|Window| WINDOW["Backend nativo de janela"]

    SCREEN --> SINK["Entrega de frames por handle"]
    WINDOW --> SINK

    SINK --> FRAME["VideoFrame com timestamp e storage"]

    FRAME --> SCALE["Scaling / Format Conversion"]

    SCALE --> PREVIEW["Local Screen Share Preview"]

    SCALE --> ENCODER["Encoder da track (H.264 inicial)"]

    ENCODER --> RTC["rtc Screen Share Track"]

    RTC --> SERVER["Remote Server / SFU"]
```

O compartilhamento de tela tem fonte, track e fila independentes da câmera. Mantenha resolução, cadência e bitrate próprios da tela. Em fontes com pouco movimento, reduza a cadência preservando legibilidade de texto. Observe abertura, troca e fechamento de cada fonte, incluindo redimensionamento e mudança de escala. Ofereça áudio do sistema como captura separada e indique na UI o escopo concedido pelo backend. Mantenha a reunião fora da fonte de loopback quando o sistema permitir a exclusão.

Requisitos:

- Compartilhamento de monitor inteiro.
- Compartilhamento de janela específica.
- Destruição segura de recursos GPU.
- Liberação de dispositivos de captura.
- Liberação de dispositivos de reprodução.
- Encerramento de conexões de rede.
- Encerramento de workers.
- Gerenciamento de modelos ONNX.
- Gerenciamento de recursos associados a participantes remotos.

## 13. Contrato de buffers e timestamps

O código de mídia representa formatos e tempos explicitamente para ligar captura, processamento, codecs e apresentação sem conversões implícitas.

| Valor | Conteúdo | Responsável |
| --- | --- | --- |
| Frame decodificado | Dimensões, pixel format, planos e strides, range e matriz de cor, timestamp e armazenamento | Backend de captura ou decoder |
| Unidade de acesso codificada | Codec e perfil, unidades NAL quando aplicável, timestamp e indicador de quadro chave | Encoder ou depacketizer |
| Bloco PCM | Taxa de amostragem, layout de canais, formato de amostra e timestamp | Captura, processamento de áudio ou decoder |
| Superfície nativa | Handle retido, dispositivo ou adaptador, formato, planos e regra de sincronização e devolução ao pool | Adaptador que importou ou recebeu a superfície |

Use um relógio monotônico para correlacionar captura, enfileiramento, entrega de mídia e apresentação. Converta timestamps para a base RTP negociada perto da fronteira de transporte. Na recepção, faça a correspondência temporal entre áudio e vídeo com os dados do transporte e os clocks de reprodução. Preserve o tratamento de wraparound na fronteira RTP.

Normalize espaços e faixas de cor com base no formato capturado. NV12, I420 e BGRA possuem representações diferentes de planos, alinhamento e stride. A apresentação precisa validar cores com padrões de referência, inclusive BT.601 e BT.709 quando usados. Não reaproveite buffers enquanto encoder, preview ou GPU ainda os referenciam.

### Critério de zero-copy

Registre separadamente as fronteiras de captura → efeitos → encoder, captura → preview e decoder → GPUI, para cada fonte e direção aplicável. Conte importação direta, cópia GPU→GPU, upload CPU→GPU, readback GPU→CPU e cópia em CPU. Declare zero-copy no trecho onde consumidor e produtor usam a mesma alocação de pixels. Uma conversão de formato ou composição pode produzir outra superfície na GPU e ainda preservar o percurso sem tráfego de pixels pela CPU.

Retenha o buffer, textura ou descritor até o término do consumidor assíncrono. Valide compatibilidade de formato, modificador ou layout, dispositivo, flags de uso e sincronização. Se a negociação falhar, faça uma conversão em GPU quando possível. Use o fallback em CPU na fronteira que exigir acesso aos pixels, com pool limitado e instrumentação. [wgpu Device](https://docs.rs/wgpu/latest/wgpu/struct.Device.html) · [PipeWire DMA-BUF](https://docs.pipewire.org/1.4/page_dma_buf.html)

## 14. Prova de captura e compartilhamento por plataforma

| Alvo | Câmera e tela | H.264 e apresentação | Fallback a validar |
| --- | --- | --- | --- |
| macOS | AVFoundation e ScreenCaptureKit por bindings `objc2`. Reter `CVPixelBuffer` e usar superfícies compatíveis com Metal | VideoToolbox recebe e devolve buffers Core Video conforme a sessão. Importar planos no Metal e entregar NV12 full range ao GPUI conforme a seção 9 | Conversão de formato em Metal ou imagem em CPU quando o consumidor exigir |
| Windows | Media Foundation Source Reader para câmera e Windows Graphics Capture para monitor e janela. Obter superfícies D3D11 quando a fonte fornecer | Usar `IMFDXGIDeviceManager` com transformações Media Foundation que aceitam D3D11. Compartilhar recursos compatíveis ou converter BGRA → NV12 na GPU | `RenderImage` para preview quando o renderer exigir CPU. Manter o codec em D3D11 onde possível |
| Linux Wayland | V4L2 para câmera e `ashpd` + portal ScreenCast + `pipewire` para monitor e janela. Negociar DMA-BUF quando disponível | VA-API via `libavcodec`, com importação ou exportação de DMA-BUF onde driver e formato permitirem. Provar o caminho com o renderer Vulkan | V4L2 mapeado para câmera, memória compartilhada PipeWire para tela e `RenderImage` para apresentação |

- **macOS.** Prove câmera interna e USB, seleção de tela e janela, escala ao mover a janela entre monitores e encerramento após revogação. Exercite CoreAudio e áudio de tela conforme a versão mínima do sistema. [AVFoundation](https://docs.rs/objc2-av-foundation/) · [ScreenCaptureKit](https://docs.rs/objc2-screen-capture-kit/) · [VideoToolbox](https://docs.rs/objc2-video-toolbox/)
- **Windows.** Vincule o picker à janela GPUI quando exigido. Recrie o pool quando a fonte mudar de tamanho, trate o fechamento da janela e prove a volta após perda do dispositivo gráfico. Valide câmera e áudio USB e selecione WASAPI loopback separadamente da entrada do microfone. [Windows Graphics Capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture) · [Media Foundation e D3D11](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts) · [WASAPI loopback](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording)
- **Linux.** Abra a conexão PipeWire pelo descritor do portal e consuma somente os nós autorizados. Registre separadamente monitor, janela e cursor em GNOME, KDE e nos demais compositores suportados. Exercite encerramento do portal e devolução do buffer ao produtor depois que os consumidores terminarem. Para câmera V4L2, prove exportação ou importação DMA-BUF no driver e os formatos reais antes de escolher o caminho. [Portal ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) · [PipeWire Rust](https://pipewire.pages.freedesktop.org/pipewire-rs/pipewire/) · [V4L2 DMA-BUF](https://www.kernel.org/doc/html/latest/userspace-api/media/v4l/dmabuf.html)

## 15. Seleção de codecs e fallback de hardware

A primeira chamada deve demonstrar Opus e H.264 bidirecionais. A escolha do codec surge da negociação remota e da capacidade local confirmada.

1. Descubra codecs, perfis, níveis, formatos de memória e resoluções que os backends conseguem abrir na máquina.
2. Intersecte a capacidade local com os perfis e modalidades do SDP, incluindo o packetization mode e os parâmetros de H.264 usados pelo adapter existente.
3. Abra a sessão do codec antes de tratar aquela configuração como disponível. Exponha separadamente a implementação do codec e a aceleração realmente usada.
4. Valide frames chave, SPS/PPS e mudanças de resolução. Na transição entre caminhos, descarte unidades de acesso que dependam de um estado de decoder anterior e sinalize o próximo ponto de recuperação.
5. Se a sessão de hardware falhar, selecione fallback de software compatível com o perfil negociado. Se o fallback não oferecer aquele perfil, coordene a mudança com o mecanismo de sessão suportado pelo remoto.
6. Compare bitrate real, latência, CPU, memória e comportamento sob perda. Avalie VP8, VP9 ou AV1 somente quando a negociação ou um formato de arquivo motivar a inclusão.

Registre capacidades distintas para encode e decode. Um driver pode aceitar decodificar um perfil sem fornecer encoder equivalente. Compare VideoToolbox, Media Foundation e VA-API com OpenH264 como referência de software. No Linux, selecione `libavcodec` via `ffmpeg-next`, com `ffmpeg-sys-next` onde for necessário acessar `AVHWDeviceContext`, `AVHWFramesContext` e o mapeamento de superfícies. Preserve o `AVFrame` de hardware enquanto houver consumidores. `cros-libva` é uma opção de nível mais baixo se já existir um componente de codec que resolva a submissão de H.264 e o gerenciamento de superfícies. [FFmpeg HWContext](https://ffmpeg.org/doxygen/trunk/hwcontext_8h.html) · [ffmpeg-sys-next](https://docs.rs/ffmpeg-sys-next/) · [cros-libva](https://docs.rs/crate/cros-libva/latest)

[openh264](https://docs.rs/openh264/) · [VideoToolbox](https://docs.rs/objc2-video-toolbox/) · [Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) · [VA-API](https://github.com/intel/libva)

## 16. Relógios, mixagem e qualidade de voz

O dispositivo de captura, a saída de áudio e o relógio da rede podem progredir em ritmos diferentes. O mixer observa a ocupação dos buffers e o tempo de reprodução para ajustar a reamostragem e evitar crescimento contínuo da latência.

- Mantenha callbacks CPAL curtos. Pré-aloque os buffers e mova amostras sem esperar por sockets, locks ou pela thread de UI.
- Procure honrar a frequência de processamento prevista pelo APM, normalmente em blocos de 10 ms. Agrupe os blocos conforme a duração esperada pelo encoder Opus.
- Mantenha políticas de PLC e FEC ligadas ao prazo de reprodução. A recuperação de um pacote atrasado tem valor enquanto a próxima amostra planejada ainda não foi entregue.
- Alimente o AEC com a referência do render da saída em uso. Ao trocar alto-falante ou fone, atualize o atraso e meça novamente a qualidade.
- Teste mudo, fala simultânea, ruído contínuo, clipping, Bluetooth e mudança de taxa de amostragem.
- Mantenha voz, áudio remoto e áudio compartilhado identificados até a mixagem prevista. A referência do AEC, o volume local e o áudio transmitido são saídas distintas do pipeline.
- Para comparar Sonora e WebRTC APM, registre atraso, eco residual, qualidade percebida e carga sob o mesmo dispositivo e nível de volume.

[CPAL](https://github.com/RustAudio/cpal) · [rubato](https://docs.rs/rubato/) · [Sonora](https://docs.rs/sonora/)

## 17. Inferência e composição de vídeo

Use `wgpu` + WGSL para escala, conversão de cor, máscara, desfoque, fundo virtual, marca d'água e demais efeitos de composição. Prévia e encoder consomem o resultado do mesmo efeito, com transformações de apresentação como espelhamento aplicadas apenas onde previsto. Quando a interop com `wgpu` falhar, preserve o vídeo sem efeitos ou use um caminho GPU nativo que se justifique pelo ganho medido.

1. Escolha um modelo ONNX com licença compatível e valide a qualidade da máscara no desfoque, na substituição de fundo e em movimento. Execute inferência em resolução menor que a do vídeo. Reutilize a máscara entre frames quando a qualidade permitir.
2. Use `ort` para avaliar aceleração. No macOS, compare CoreML e registre se o modelo executa em GPU, Neural Engine ou CPU. No Windows, DirectML é uma opção DX12 via `ort`. A integração com WinML requer avaliação do runtime e do binding. No Linux, avalie CUDA no hardware NVIDIA, OpenVINO GPU no hardware Intel e o caminho CPU para os demais alvos. Valide quais nós executam no provider e o que o pacote realmente carrega. [ONNX Runtime EPs](https://onnxruntime.ai/docs/execution-providers/) · [CoreML](https://onnxruntime.ai/docs/execution-providers/CoreML-ExecutionProvider.html) · [DirectML](https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html)
3. Use I/O Binding quando provider, dispositivo e alocação permitirem compartilhar tensores. Se a interop exigir transferência, reduza a entrada do modelo na GPU, transfira apenas o tensor reduzido e volte com a máscara para a composição. Meça as duas fronteiras. [I/O Binding do ONNX Runtime](https://onnxruntime.ai/docs/performance/tune-performance/iobinding.html)
4. Use `tract` como referência Rust em CPU e como fallback para modelos dentro do orçamento de latência e dos operadores suportados. Limite instâncias e texturas intermediárias. Em sobrecarga, reduza a cadência de inferência e desative o efeito se necessário para sustentar a chamada.
5. Registre p50/p95 de inferência, composição, conversão, upload, readback e encode, junto com frames perdidos. Compare preview e vídeo recebido em um segundo cliente com movimento, pouca luz e mudança de cena.

[tract](https://github.com/sonos/tract) · [ort](https://docs.rs/ort/) · [wgpu](https://github.com/gfx-rs/wgpu)

## 18. Reprodução de anexos, gravação e formatos

A prévia de anexos usa o mesmo destino de apresentação GPUI que o vídeo remoto. O fluxo de arquivo tem seu próprio demux, controle de busca temporal e política de buffer.

| Recurso | Formatos de partida | Critério de expansão |
| --- | --- | --- |
| Imagem e animação | PNG, JPEG e GIF conforme features do decoder | Medir memória, limites de dimensão e cancelamento ao trocar de anexo |
| Áudio de arquivo | Formatos cobertos pela versão e features de Symphonia | Exercitar duração, busca e retomada com os formatos reais do produto |
| Vídeo de arquivo | H.264 apenas em containers que o demux escolhido suportar | Cobrir seek, duração, orientação, sincronização e perfis antes de ampliar |
| Exportação PCM | WAV via `hound` quando requerida | Confirmar sample format, taxa e canais na gravação |
| Gravação local com vídeo | Container e codecs escolhidos conforme o requisito | Validar finalização, recuperação após encerramento e sincronização A/V |

Trate a preparação do decoder e a leitura de conteúdo fora da UI. Interrompa o decode quando o preview fechar ou o anexo mudar. Para vídeo, uma busca pode precisar reabrir o decode no quadro chave anterior. Ligue a reprodução ao seu relógio de mídia para retomar com áudio e vídeo coerentes.

O muxer de gravação recebe dados já codificados quando isso preservar o formato desejado. Separe a fila de escrita em disco do caminho de tempo real e exponha falha de gravação sem interromper a mídia da chamada. Preserve as regras do serviço para gravação remota.

[image](https://docs.rs/image/) · [Symphonia](https://docs.rs/symphonia/) · [hound](https://docs.rs/hound/) · [libavformat](https://ffmpeg.org/libavformat.html)

## 19. Gerenciamento de sessões e recursos

Cada câmera, dispositivo de áudio, track remota e fonte de compartilhamento tem recursos e política de falha próprios. O controlador coordena o encerramento sem depender do tempo de vida de uma view.

### 19.1. Ciclo de vida das sessões

```mermaid
stateDiagram-v2
    [*] --> Idle

    Idle --> Initializing
    Initializing --> Ready
    Initializing --> Failed

    Ready --> Running
    Running --> Paused
    Paused --> Running

    Running --> Reconnecting
    Reconnecting --> Running
    Reconnecting --> Failed

    Running --> Stopping
    Paused --> Stopping
    Ready --> Stopping
    Reconnecting --> Stopping

    Failed --> Stopping

    Stopping --> Idle
```

Cada sessão de mídia deve possuir um ciclo de vida explícito.

O controlador de reunião é responsável pelo ciclo de vida dos recursos de mídia e é observado pelas views GPUI.

A interface deve apenas consumir o estado e solicitar operações ao
controller responsável.

### 19.2. Gerenciamento de memória

Requisitos:

- Utilizar buffer pools.
- Utilizar texture pools quando apropriado.
- Evitar alocações a cada frame.
- Evitar clonagem desnecessária de estruturas.
- Evitar filas ilimitadas.
- Evitar retenção de frames antigos.
- Evitar conversões repetidas de formatos.
- Compartilhar referências de maneira segura.
- Liberar imediatamente recursos de participantes desconectados.
- Liberar decoders de streams que não precisam mais ser recebidos.
- Controlar a quantidade de modelos ONNX carregados.
- Não carregar modelos de segmentação antes de serem necessários.
- Não manter a câmera ativa quando não houver consumidor.
- Não manter o microfone ativo após o encerramento da sessão.

#### Estratégia de backpressure

O pipeline de vídeo deve priorizar frames recentes.

Caso o processamento esteja mais lento que a captura, não acumular
indefinidamente frames antigos.

```mermaid
flowchart LR
    CAPTURE["Video Capture"]

    CAPTURE --> QUEUE["Bounded Frame Queue"]

    QUEUE --> WORKER["Processing Worker"]

    QUEUE --> POLICY{"Queue Full?"}

    POLICY -->|Yes| DROP["Drop Obsolete Frame"]
    POLICY -->|No| CONTINUE["Continue"]

    WORKER --> ENCODER["Encoder"]
    ENCODER --> RTC["RTC"]
```

Para vídeo:

- Priorizar baixa latência.
- Descartar frames obsoletos quando necessário.
- Evitar atrasos progressivos.
- Adaptar FPS e resolução quando houver sobrecarga.

Para áudio:

- Utilizar buffers limitados.
- Preservar continuidade temporal.
- Evitar descarte arbitrário de amostras.
- Implementar mecanismos apropriados de recuperação.
- Monitorar underruns e overruns.
- Priorizar processamento sensível à latência.

---

## 20. Gerenciamento de múltiplos participantes

A arquitetura deve suportar reuniões com múltiplos participantes
simultaneamente.

Não criar uma implementação que funcione apenas para chamadas P2P
entre dois usuários.

```mermaid
flowchart TD
    SFU["Remote SFU"]

    SFU --> RTC["RTC Client"]

    RTC --> TRACK1["Participant A Video Track"]
    RTC --> TRACK2["Participant B Video Track"]
    RTC --> TRACK3["Participant C Video Track"]
    RTC --> TRACK4["Screen Sharing Track"]

    TRACK1 --> DECODER1["Video Decoder A"]
    TRACK2 --> DECODER2["Video Decoder B"]
    TRACK3 --> DECODER3["Video Decoder C"]
    TRACK4 --> DECODER4["Screen Decoder"]

    DECODER1 --> SINK1["Entrega de frames por handle A"]
    DECODER2 --> SINK2["Entrega de frames por handle B"]
    DECODER3 --> SINK3["Entrega de frames por handle C"]
    DECODER4 --> SINK4["Entrega de frames por handle Screen"]

    SINK1 --> VIDEO["Superfícies de vídeo GPUI"]
    SINK2 --> VIDEO
    SINK3 --> VIDEO
    SINK4 --> VIDEO

    STATE["Estado da reunião + viewport lógico"] --> SOLVER["Meeting Layout Engine puro"]
    SOLVER --> GALLERY["Gallery Layout"]
    SOLVER --> PRESENTATION["Presentation Layout"]
    GALLERY --> STAGE["Meeting Stage GPUI"]
    PRESENTATION --> STAGE
    VIDEO --> STAGE
```

### 20.1. Gerenciamento de tracks

Cada track deve possuir:

- Identificador único.
- Identificador do participante.
- Tipo de mídia.
- Estado.
- Codec negociado.
- Resolução atual.
- FPS atual.
- Bitrate atual.
- Estatísticas de rede.
- Estado de mute.
- Estado de disponibilidade.
- Prioridade.
- Decoder associado.
- Referência ao sink correspondente.

Tipos de tracks:

- Camera video.
- Microphone audio.
- Screen sharing video.
- Screen sharing audio.
- Tracks adicionais suportadas pelo protocolo remoto.

### 20.2. Otimização do grid de participantes

O `MeetingLayoutEngine` em `ui/meeting/meeting_layout_engine.rs` calcula
bounds em pontos lógicos sem depender de GPUI, WebRTC ou do pipeline de mídia.
`MeetingLive` fornece o espaço do stage depois da title bar, toolbar, painel de
participantes e painel flutuante atualmente aberto. A resolução física do
monitor e a resolução da câmera não são entradas do solver.

No modo Gallery, o solver avalia candidatos de colunas e linhas, desconta
padding e gaps e escolhe a maior área uniforme que respeita proporções entre
4:3 e 16:9 e tiles mínimos de 160 × 90 pontos. A proporção preferencial é
16:9. Cada linha incompleta e o grupo inteiro são centralizados. Em viewports
pequenos, os participantes que não cabem são contabilizados no controle `+N`,
que abre o painel de participantes. O estágio de dois participantes mantém a
composição PiP já existente.

No Presentation Layout, o conteúdo compartilhado usa `Contain`. A faixa
horizontal usa proporção adaptativa próxima de 1,55 e scroll horizontal; em
viewports estreitos ou retrato, ela substitui a rail lateral. Na rail, o
conteúdo compartilhado conserva a área principal e thumbnails podem rolar
verticalmente. Ambos os modos recebem bounds do mesmo solver.

O resultado é memorizado pela geometria do viewport, modo e quantidade
visível. Atualizações de frames, fala e mute não mudam essa chave. Tiles usam o
ID do participante; alternar a câmera troca somente vídeo/avatar no tile. A
preferência “vídeos primeiro” captura a prioridade ao ser ativada e não move
participantes a cada atualização de câmera.

A aplicação deve evitar processar todos os vídeos com a mesma
resolução e prioridade indiscriminadamente.

Considerar:

- Participantes visíveis.
- Participantes ocultos.
- Participantes fixados.
- Participante ativo.
- Participante que está falando.
- Compartilhamento de tela.
- Dimensões do tile.
- Resolução efetivamente necessária.
- Capacidade do hardware.
- Largura de banda disponível.

Quando o servidor remoto oferecer suporte:

- Solicitar camadas de simulcast apropriadas.
- Alterar subscriptions.
- Reduzir resolução de participantes em tiles pequenos.
- Suspender subscriptions de participantes não visíveis.
- Priorizar compartilhamento de tela.
- Priorizar participante fixado.
- Priorizar conteúdo em destaque.

Não assumir que todos esses recursos estarão disponíveis no servidor
remoto ou no protocolo utilizado pelo Microsoft Teams.

### 20.3. Active speaker detection

Implementar detecção de participante ativo utilizando:

- Informações de nível de áudio disponibilizadas pelo protocolo.
- RTP audio level extensions, quando negociadas.
- Eventos do servidor remoto.
- Análise PCM, quando necessária.

O resultado deve alimentar:

- Indicadores visuais de quem está falando.
- Destaque do participante ativo.
- Ordenação dinâmica do grid, quando configurada.
- Estratégias de prioridade de vídeo.

Evitar alterações excessivas na posição dos participantes.

Implementar mecanismos de estabilização e debounce apropriados.

---

## 21. Controle adaptativo de qualidade

A aplicação deve adaptar dinamicamente a qualidade da mídia de acordo
com as condições reais de execução.

### 21.1. Métricas consideradas

- RTT.
- Packet loss.
- Jitter.
- Available bitrate.
- Bitrate de envio.
- Bitrate de recebimento.
- FPS capturado.
- FPS processado.
- FPS codificado.
- FPS renderizado.
- Tempo de encoding.
- Tempo de decoding.
- Tempo de inferência.
- Ocupação das filas.
- Frames descartados.
- Utilização de CPU.
- Utilização de GPU, quando mensurável.
- Disponibilidade de aceleração por hardware.

### 21.2. Pipeline de controle

```mermaid
flowchart TD
    RTC["RTC Statistics"]

    RTC --> NETWORK["Network Metrics"]

    ENCODER["Encoder Statistics"] --> PERFORMANCE["Performance Metrics"]

    DECODER["Decoder Statistics"] --> PERFORMANCE

    GPU["GPU Processing Statistics"] --> PERFORMANCE

    NETWORK --> CONTROLLER["Adaptive Quality Controller"]

    PERFORMANCE --> CONTROLLER

    CONTROLLER --> BITRATE["Adjust Encoder Bitrate"]
    CONTROLLER --> FPS["Adjust FPS"]
    CONTROLLER --> RESOLUTION["Adjust Resolution"]
    CONTROLLER --> EFFECTS["Adjust Effects Quality"]
    CONTROLLER --> SUBSCRIPTIONS["Adjust Remote Subscriptions"]
```

O controle adaptativo deve integrar-se aos mecanismos de estimativa
de largura de banda e congestionamento fornecidos pela versão
selecionada de rtc.

Não implementar um algoritmo completo de congestion control do zero
quando a biblioteca já oferecer essa funcionalidade.

Entretanto, a aplicação ainda precisa conectar as estimativas
produzidas pelo RTC às configurações reais dos encoders.

### 21.3. Degradação controlada de qualidade

Em situações de sobrecarga, considerar:

- Redução da resolução de vídeo.
- Redução do FPS.
- Redução do bitrate.
- Redução da frequência de inferência.
- Utilização de modelos de segmentação mais leves.
- Redução da qualidade dos efeitos.
- Redução da qualidade de streams remotos secundários.
- Desativação temporária de recursos não essenciais.

Priorizar:

1. Continuidade do áudio.
2. Estabilidade da conexão.
3. Baixa latência.
4. Legibilidade do compartilhamento de tela.
5. Qualidade do vídeo principal.
6. Qualidade dos vídeos secundários.
7. Efeitos visuais opcionais.

---

## 22. Compatibilidade com Microsoft Teams

Este é um ponto crítico da arquitetura.

A utilização de uma biblioteca WebRTC completa em Rust não garante,
por si só, compatibilidade com reuniões reais do Microsoft Teams.

WebRTC resolve a infraestrutura padronizada de transporte e mídia.

O Microsoft Teams pode utilizar mecanismos próprios de:

- Autenticação.
- Sinalização.
- Gerenciamento de reuniões.
- Gerenciamento de participantes.
- Negociação de mídia.
- Extensões RTP.
- Configuração de tracks.
- Identificação de streams.
- Controle de subscriptions.
- Gerenciamento de sessões.
- Reconexão.
- Recursos específicos de conferência.
- Negociação de codecs.
- Políticas de acesso.
- Compatibilidade entre clientes.

### 22.1. Arquitetura proposta

```mermaid
flowchart TD
    UI["Interface de reunião GPUI"]

    UI --> MEETING["Rust Meeting Controller"]

    MEETING --> AUTH["Authentication Services"]

    MEETING --> SIGNALING["Teams Signaling Adapter"]

    MEETING --> PARTICIPANTS["Participant Management"]

    MEETING --> TRACKS["Media Track Management"]

    SIGNALING <--> TEAMS["Microsoft Teams Services"]

    TRACKS <--> RTC["WebRTC.rs"]

    RTC <--> MEDIA_SERVER["Remote Media Infrastructure"]

    TRACKS <--> PIPELINE["Media Integration Pipeline"]
```

### 22.2. Estratégia obrigatória

- Analisar a implementação existente no projeto.
- Identificar os componentes de sinalização já implementados.
- Preservar autenticação funcional.
- Preservar comportamentos já validados.
- Separar sinalização de transporte multimídia.
- Separar gerenciamento de reuniões de captura de dispositivos.
- Investigar requisitos específicos de interoperabilidade.
- Validar negociação SDP.
- Validar codecs.
- Validar extensões RTP.
- Validar recebimento de áudio.
- Validar envio de áudio.
- Validar recebimento de vídeo.
- Validar envio de vídeo.
- Validar compartilhamento de tela.
- Validar reconexão.

Não substituir o protocolo de sinalização existente simplesmente por
um WebSocket genérico.

Não assumir que o Microsoft Teams utiliza um SFU genérico compatível
automaticamente com qualquer implementação WebRTC.

A compatibilidade real precisa ser demonstrada por testes.

---

## 23. Reconexão e recuperação de falhas

A arquitetura deve ser resiliente a mudanças no ambiente do usuário.

### 23.1. Cenários obrigatórios

- Desconexão de câmera USB.
- Reconexão de câmera USB.
- Desconexão de microfone USB.
- Reconexão de microfone USB.
- Desconexão de headset Bluetooth.
- Reconexão de headset Bluetooth.
- Alteração de dispositivo de áudio padrão.
- Desconexão de monitor externo.
- Reconexão de monitor externo.
- Alteração de resolução de monitor.
- Fechamento da janela compartilhada.
- Revogação de permissões.
- Falha de captura.
- Falha de reprodução.
- Falha de encoder.
- Falha de decoder.
- Falha de processamento GPU.
- Falha de inferência ONNX.
- Interrupção de rede.
- Mudança de rede.
- Reconexão Wi-Fi.
- Alteração de endereço IP.
- Suspensão do sistema.
- Retorno da suspensão.

### 23.2. Fluxo de recuperação

```mermaid
flowchart TD
    EVENT["Device or Network Failure"]

    EVENT --> CONTROLLER["Session Controller"]

    CONTROLLER --> CLASSIFY{"Failure Type"}

    CLASSIFY -->|Device| DEVICE["Recover or Replace Device"]

    CLASSIFY -->|Network| NETWORK["Reconnect or ICE Restart"]

    CLASSIFY -->|Encoder| ENCODER["Restart Encoder"]

    CLASSIFY -->|Decoder| DECODER["Restart Decoder"]

    CLASSIFY -->|GPU| GPU["Recover GPU Resources"]

    DEVICE --> VERIFY["Validate Recovery"]
    NETWORK --> VERIFY
    ENCODER --> VERIFY
    DECODER --> VERIFY
    GPU --> VERIFY

    VERIFY --> SUCCESS{"Recovered?"}

    SUCCESS -->|Yes| RUNNING["Resume Session"]

    SUCCESS -->|No| FALLBACK["Fallback or Controlled Failure"]

    FALLBACK --> UI["Notify User"]
```

Não reiniciar toda a aplicação quando apenas um componente falhar.

Sempre que possível:

- Reiniciar somente o recurso afetado.
- Preservar a sessão da reunião.
- Preservar as demais tracks.
- Preservar a interface.
- Evitar interrupções desnecessárias.
- Informar claramente o estado ao usuário.

---

## 24. Segurança e privacidade

A aplicação deve respeitar as permissões e mecanismos de segurança
de cada sistema operacional.

### 24.1. Dispositivos

- Não iniciar câmera sem autorização.
- Não iniciar microfone sem autorização.
- Não compartilhar tela sem autorização.
- Não capturar áudio do sistema sem autorização.
- Informar visualmente quando um dispositivo estiver ativo.
- Encerrar efetivamente a captura quando solicitado.
- Não manter dispositivos ativos após o encerramento da reunião.
- Tratar permissões negadas.
- Tratar permissões revogadas.
- Permitir recuperação após alteração de permissões.

### 24.2. Comunicação

- Utilizar mecanismos de segurança oferecidos pelo rtc.
- Utilizar DTLS e SRTP conforme negociação WebRTC.
- Utilizar TLS para serviços de sinalização.
- Validar certificados.
- Não desativar validação TLS.
- Não implementar algoritmos criptográficos próprios.
- Não registrar credenciais em logs.
- Não registrar tokens de autenticação em logs.
- Não registrar conteúdo sensível desnecessariamente.

### 24.3. Armazenamento local

Utilizar mecanismos seguros de armazenamento de credenciais.

| Sistema operacional | Tecnologia candidata |
|---|---|
| macOS | Keychain |
| Windows | Credential Manager |
| Linux | Secret Service / KWallet |

Pode ser utilizada uma biblioteca Rust multiplataforma, como `keyring`,
desde que os backends selecionados atendam aos requisitos.

Não armazenar credenciais sensíveis em arquivos JSON desprotegidos.

Não armazenar tokens de autenticação diretamente no SQLite sem uma
estratégia apropriada de proteção.

---

## 25. Observabilidade e diagnóstico

A aplicação deve fornecer ferramentas suficientes para diagnosticar
problemas multimídia e de comunicação em tempo real.

### 25.1. Tecnologias

| Tecnologia | Responsabilidade |
|---|---|
| tracing | Logs e eventos estruturados |
| tracing-subscriber | Configuração e consumo dos eventos |
| OpenTelemetry | Instrumentação opcional |
| Eventos do pipeline | Contadores por etapa e backend com volume limitado |
| Métricas de frame GPUI | Tempo de layout, paint, upload e custo do atlas |
| Instruments | Profiling no macOS |
| Windows Performance Analyzer | Profiling no Windows |
| perf | Profiling no Linux |

### 25.2. Métricas obrigatórias

#### Captura

- Dispositivo ativo.
- Resolução negociada.
- FPS solicitado.
- FPS real.
- Formato de pixels.
- Taxa de captura.
- Falhas de captura.
- Tempo de inicialização.
- Tempo de recuperação de dispositivo.

#### Processamento de vídeo

- H.264 de software e hardware. [openh264](https://docs.rs/openh264/) · [VideoToolbox](https://docs.rs/objc2-video-toolbox/) · [Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) · [FFmpeg HWContext](https://ffmpeg.org/doxygen/trunk/hwcontext_8h.html)
- AV1 e VP8/VP9. [rav1e](https://github.com/xiph/rav1e) · [rav1d](https://github.com/memorysafety/rav1d) · [libvpx](https://github.com/webmproject/libvpx)

- Tempo de processamento por frame.
- Tempo de inferência ONNX.
- Tempo de processamento GPU.
- Conversões de formato.
- Importações diretas, cópias CPU→CPU e GPU→GPU, uploads e readbacks de frames por etapa, quando instrumentáveis.
- Frames descartados.
- Ocupação das filas.
- Latência do pipeline.

#### Encoding e decoding

- Codec utilizado.
- Encoder utilizado.
- Decoder utilizado.
- Uso de hardware acceleration.
- Bitrate.
- FPS.
- Resolução.
- Tempo médio de encoding.
- Tempo médio de decoding.
- Quantidade de keyframes.
- Falhas.
- Frames descartados.

#### Áudio

- Sample rate.
- Quantidade de canais.
- Nível RMS.
- Nível dBFS.
- Clipping.
- Buffer underruns.
- Buffer overruns.
- Tempo de processamento.
- Latência de captura.
- Latência de reprodução.
- Estado do cancelamento de eco.
- Estado da supressão de ruído.
- Estado do controle automático de ganho.

#### WebRTC

- ICE connection state.
- Peer connection state.
- RTT.
- Jitter.
- Packet loss.
- Bitrate de envio.
- Bitrate de recebimento.
- NACK.
- PLI.
- FIR, quando aplicável.
- Estimated available bandwidth.
- Selected candidate pair.
- Tipo de transporte.
- Codec negociado.
- Resolução dos streams.
- FPS dos streams.

#### Interface gráfica

- FPS da interface.
- Tempo de renderização.
- Tempo de resposta das interações.
- Quantidade de delegates ativos.
- Tempo de criação de componentes.
- Utilização de memória.
- Utilização de CPU.
- Utilização de GPU, quando mensurável.

### 25.3. Painel de diagnóstico

Implementar um painel interno de diagnóstico semelhante aos painéis
de estatísticas de chamadas encontrados em aplicações profissionais
de videoconferência.

O painel deve permitir identificar:

- Problemas de rede.
- Problemas de captura.
- Problemas de encoding.
- Problemas de decoding.
- Problemas de processamento GPU.
- Problemas de sincronização audiovisual.
- Problemas de reprodução de áudio.
- Gargalos de performance.
- Ausência de aceleração por hardware.

O painel não deve executar operações pesadas na thread de UI.

---

## 26. Metas de performance

As metas abaixo são referências iniciais de engenharia, não garantias
de performance das bibliotecas selecionadas.

Devem ser refinadas por benchmarks reais no hardware suportado.

| Métrica | Meta inicial |
|---|---|
| FPS da interface | 60 FPS ou superior, conforme monitor |
| Tempo por frame de UI a 60 FPS | Até 16,67 ms |
| Preview de câmera | 30 FPS estáveis em hardware adequado |
| Vídeo de câmera | 720p / 1080p, conforme capacidade |
| Compartilhamento de tela | Até 1080p/1440p ou superior, conforme capacidade |
| Processamento de áudio | Dentro do prazo de cada bloco PCM |
| Filas de vídeo | Limitadas e monitoradas |
| Crescimento de memória | Sem crescimento contínuo em sessões longas |
| Latência de mídia | Minimizar e medir ponta a ponta |
| Encoding | Hardware acceleration quando suportada |
| Decoding | Hardware acceleration quando suportada |
| Bloqueios da thread de UI | Evitar bloqueios perceptíveis |
| Reconexão de dispositivos | Automática quando possível |
| Estabilidade | Validar chamadas de longa duração |

Não estabelecer metas absolutas de CPU e memória sem definir:

- Hardware de referência.
- Sistema operacional.
- Quantidade de participantes.
- Resolução.
- FPS.
- Codecs utilizados.
- Estado dos efeitos.
- Estado do compartilhamento de tela.
- Quantidade de streams decodificados.

### 26.1. Cenários de benchmark

| Cenário | Descrição |
|---|---|
| Idle | Aplicação aberta sem reunião |
| Chat | Conversa extensa com imagens e GIFs |
| Camera preview | Preview local de câmera |
| Audio call | Reunião somente com áudio |
| Video call | Reunião com dois participantes |
| Small meeting | Reunião com quatro participantes |
| Medium meeting | Reunião com nove participantes |
| Large meeting | Reunião com dezesseis ou mais participantes |
| Background blur | Reunião com desfoque ativo |
| Background replacement | Reunião com fundo virtual |
| Screen sharing | Compartilhamento de tela ativo |
| Combined media | Câmera, áudio e compartilhamento simultâneos |
| Device recovery | Remoção e reconexão de dispositivos |
| Network degradation | Simulação de latência e perda de pacotes |
| Long-running meeting | Testes de estabilidade prolongados |

Registrar resultados comparáveis entre macOS, Windows e Linux.

Compare os alvos GPUI nas mesmas condições:

- Mesmos dispositivos.
- Mesma resolução.
- Mesmo FPS.
- Mesmo codec, quando possível.
- Mesma quantidade de participantes.
- Mesmas condições de rede.
- Mesmos efeitos ativos.

A diferença de desempenho precisa ser demonstrada por medições reais, incluindo RSS, memória gráfica, consumo de CPU e latência.

---

## 27. Estrutura de referência do projeto

```text
desktop/
├── Cargo.toml
├── Cargo.lock
├── src/
│   ├── main.rs
│   ├── domain/
│   ├── application/
│   │   ├── startup/
│   │   ├── authentication/
│   │   ├── chat/
│   │   ├── calendar/
│   │   ├── synchronization/
│   │   └── meetings/
│   ├── infrastructure/
│   │   ├── local/
│   │   └── remote/
│   │       ├── teams/
│   │       ├── signaling/
│   │       └── rtc/
│   ├── ui/
│   │   ├── windows/
│   │   ├── components/
│   │   ├── themes/
│   │   ├── i18n/
│   │   ├── chat/
│   │   │   ├── messages/
│   │   │   ├── attachments/
│   │   │   ├── renderers/
│   │   │   ├── reactions/
│   │   │   └── composer/
│   │   ├── meetings/
│   │   │   ├── prejoin/
│   │   │   ├── participants/
│   │   │   ├── video_grid/
│   │   │   ├── controls/
│   │   │   ├── screen_sharing/
│   │   │   └── device_selection/
│   │   ├── calendar/
│   │   ├── settings/
│   │   ├── previewers/
│   │   ├── popovers/
│   │   ├── dialogs/
│   │   └── notifications/
│   ├── media/
│   │   ├── capture/
│   │   │   ├── camera.rs
│   │   │   ├── microphone.rs
│   │   │   ├── screen.rs
│   │   │   ├── window.rs
│   │   │   └── devices.rs
│   │   ├── playback/
│   │   │   ├── audio.rs
│   │   │   ├── video.rs
│   │   │   └── mixer.rs
│   │   ├── codecs/
│   │   │   ├── video_encoder.rs
│   │   │   ├── video_decoder.rs
│   │   │   ├── opus_encoder.rs
│   │   │   ├── opus_decoder.rs
│   │   │   └── formats.rs
│   │   ├── effects/
│   │   │   ├── segmentation.rs
│   │   │   ├── background_blur.rs
│   │   │   ├── background_replacement.rs
│   │   │   ├── color_adjustment.rs
│   │   │   ├── composition.rs
│   │   │   └── gpu.rs
│   │   ├── audio_processing/
│   │   │   ├── processing.rs
│   │   │   ├── echo_reference.rs
│   │   │   ├── resampling.rs
│   │   │   ├── voice_activity.rs
│   │   │   └── audio_meter.rs
│   │   ├── orchestration/
│   │   │   ├── session.rs
│   │   │   ├── video_pipeline.rs
│   │   │   ├── audio_pipeline.rs
│   │   │   ├── screen_pipeline.rs
│   │   │   ├── synchronization.rs
│   │   │   ├── quality_controller.rs
│   │   │   └── recovery.rs
│   │   └── platform/
│   │       ├── macos/
│   │       ├── windows/
│   │       └── linux/
│   └── diagnostics/
├── assets/
│   ├── icons/
│   ├── fonts/
│   ├── backgrounds/
│   ├── shaders/
│   ├── models/
│   └── mock-media/
├── tests/
│   ├── unit/
│   ├── integration/
│   ├── end-to-end/
│   ├── interoperability/
│   ├── visual-regression/
│   ├── performance/
│   └── platform/
├── scripts/
│   ├── build/
│   ├── package/
│   └── diagnostics/
└── docs/
    ├── architecture.md
    ├── media-pipelines/
    ├── platform-support/
    └── benchmarks/
```

A árvore descreve responsabilidades. Crie módulos conforme os recursos ganharem consumidores reais. Extraia crates quando a fronteira de build ou o compartilhamento com outro consumidor justificar.

---

## 28. Mídia no GPUI

O GPUI usa `native-media-engine` como limite hexagonal para inventário, permissões, captura, codecs e reprodução. `native-media-effects` fornece processamento de vídeo. Os adaptadores do engine encapsulam APIs de cada plataforma; aplicação e interface consomem esses serviços sem depender de outra implementação de UI ou de bindings locais dentro do crate desktop.

| Responsabilidade | Dono no GPUI |
| --- | --- |
| Inventário, seleção e permissões | Serviços e portas de dispositivos do `native-media-engine` |
| Microfone, Opus e reprodução remota | Portas de áudio de chamada e adaptadores do `native-media-engine` |
| Câmera, preview e captura local | Portas de vídeo e adaptadores do `native-media-engine` |
| Compartilhamento de tela/janela | `VideoIoService`, enumeração de fontes e adaptadores de captura do `native-media-engine` |
| Tracks, RTP, ICE/TURN, DTLS/SRTP e canais de dados | `webrtc` assíncrono |
| Sinalização e contratos de SDP Teams | Adaptador Teams do crate desktop |
| Apresentação de frames | GPUI, consumindo snapshots fora de `Render` |

Na implementação atual, `application/meeting_call.rs` coordena a chamada Teams e converte os contratos da engine para tipos de domínio da aplicação. `infrastructure/local/media_devices.rs` adapta os serviços locais de dispositivos e mídia. O preview de anexos mantém resolução de arquivos, demux MP4 e decodificação de PDF/GIF na infraestrutura local; decodificação de AAC/H.264 e saída de áudio são delegadas à engine. A UI agenda essas operações, converte os pixels em `RenderImage` e apresenta o resultado. Assim, integração Teams e formatos de anexos permanecem específicos do produto, enquanto acesso nativo a dispositivos, áudio e codecs fica nas crates de mídia.

O GPUI fixa `webrtc` 0.21.3 com runtime Tokio. O driver cuida do transporte; a aplicação coordena tracks e os contratos Teams. `rtc` é o core Sans-I/O interno dessa camada e não é dirigido diretamente pelo aplicativo.

---

## 29. Estratégia de implementação por etapas

### Etapa 1 — Auditoria e preparação

- Mapear os fluxos e contratos ativos no crate desktop e nas interfaces do `native-media-engine`.
- Conferir o código ativo quando a documentação descrever recursos ainda em planejamento.
- Identificar capacidades já presentes no GPUI e medir o caminho CPU como referência.
- Fixar a revisão do GPUI após a prova de janela, acessibilidade e apresentação de vídeo por alvo.
- Definir versão de rtc ou webrtc.
- Fixar os bindings nativos por alvo e controlar suas features no Cargo.
- Validar compatibilidade das dependências.
- Validar condições de licenciamento.
- Elaborar matriz de migração.
- Criar ambiente de build multiplataforma.

### Etapa 2 — Fundação GPUI e Rust

- Criar a aplicação e as janelas GPUI.
- Compor views e estado tipado com ações, foco e navegação.
- Conectar o core Rust e a persistência por conta.
- Resolver o login no navegador do sistema.
- Adaptar os modelos de apresentação e as projeções de chat.
- Prototipar CPAL e provar cedo a passagem de um frame nativo da captura ou decoder ao GPUI em cada alvo. Medir o fallback `RenderImage` em paralelo.
- Avaliar `hayro` para preview de PDF.
- Integrar sistema de temas.
- Integrar tratamento de erros.
- Integrar logs estruturados.

### Etapa 3 — Dispositivos e captura

- Implementar enumeração de câmeras.
- Implementar enumeração de microfones.
- Implementar enumeração de alto-falantes.
- Implementar hotplug.
- Implementar seleção de dispositivos.
- Implementar captura de câmera.
- Implementar preview de câmera.
- Implementar captura PCM.
- Implementar reprodução PCM.
- Implementar captura de monitor.
- Implementar captura de janela.
- Implementar tratamento de permissões.
- Validar reconexão de dispositivos.

### Etapa 4 — Prova de interoperabilidade RTC

- Integrar rtc ou webrtc.
- Integrar transporte assíncrono.
- Integrar sinalização existente.
- Validar negociação de sessão.
- Validar ICE.
- Validar DTLS.
- Validar SRTP.
- Validar codecs negociados.
- Validar envio e recebimento de mídia.
- Validar integração com Microsoft Teams, quando aplicável.

Esta etapa deve acontecer antes de investir excessivamente em efeitos
avançados ou otimizações GPU.

A interoperabilidade com o servidor remoto é um requisito crítico.

### Etapa 5 — Codecs

- Integrar OpenH264 como referência de software e avaliar hardware por SO.
- Integrar `libopus` via `opus` como referência e comparar `ruopus` no mesmo percurso de chamada.
- Implementar encoding de vídeo.
- Implementar decoding de vídeo.
- Implementar encoding de áudio.
- Implementar decoding de áudio.
- Implementar conversão de formatos.
- Implementar timestamps.
- Integrar codecs ao rtc.
- Validar hardware acceleration.
- Implementar fallback por software.

### Etapa 6 — Reuniões completas

- Implementar gerenciamento de participantes.
- Implementar gerenciamento de tracks.
- Implementar envio de áudio.
- Implementar recebimento de áudio.
- Implementar envio de vídeo.
- Implementar recebimento de vídeo.
- Implementar grid de participantes.
- Implementar mute/unmute.
- Implementar ativação/desativação de câmera.
- Implementar troca de dispositivos.
- Implementar compartilhamento de tela.
- Implementar reconexão.

### Etapa 7 — Processamento avançado de áudio

- Avaliar WebRTC APM.
- Avaliar Sonora.
- Selecionar biblioteca principal.
- Integrar cancelamento de eco.
- Integrar supressão de ruído.
- Integrar controle automático de ganho.
- Integrar resampling.
- Integrar áudio de referência.
- Integrar indicadores de nível.
- Integrar VAD.
- Realizar testes de qualidade de áudio.

### Etapa 8 — Processamento avançado de vídeo

- Provar o modelo com `ort` acelerado onde disponível e comparar com `tract` em CPU.
- Selecionar modelos de segmentação.
- Integrar wgpu.
- Implementar desfoque de fundo.
- Implementar substituição de fundo.
- Implementar ajustes de imagem.
- Implementar composição.
- Integrar preview processado.
- Integrar frames processados ao encoder.
- Implementar controle de qualidade.
- Validar performance.

### Etapa 9 — Otimizações

- Identificar gargalos por profiling.
- Otimizar conversões de formato.
- Otimizar buffers.
- Otimizar filas.
- Otimizar processamento GPU.
- Otimizar o encaminhamento de frames, atualizações de entidades e vida útil do atlas GPUI.
- Otimizar renderização de múltiplos vídeos.
- Eliminar as cópias evitáveis identificadas na prova inicial e medir novamente captura, efeitos, codecs e apresentação.
- Implementar controle adaptativo de qualidade.
- Reduzir consumo de CPU.
- Reduzir consumo de memória.

### Etapa 10 — Validação multiplataforma

- Testar macOS.
- Testar Windows.
- Testar Linux X11.
- Testar Linux Wayland.
- Testar diferentes dispositivos.
- Testar diferentes GPUs.
- Testar permissões.
- Testar suspensão e retorno.
- Testar mudanças de rede.
- Testar hotplug.
- Testar reuniões prolongadas.
- Testar empacotamento.

### Etapa 11 — Empacotamento e regressão de mídia

- Confirmar paridade de câmera, áudio, vídeo e compartilhamento por fonte e direção.
- Conferir dependências e features de mídia dos artefatos de cada SO.
- Registrar backend efetivo, fallback e medições por plataforma.

---

## 30. Build e distribuição multiplataforma

### 30.1. Ferramentas

| Tecnologia | Responsabilidade |
| --- | --- |
| Cargo | Build, features por alvo e lockfile |
| SDK Apple e MSVC | Toolchains e empacotamento desktop por plataforma |
| CMake, Ninja ou compilador C/C++ | Build de dependência nativa quando requerido pelo binding selecionado |
| pkg-config e headers do sistema | Resolver dependências Linux como ALSA, PipeWire e VA-API |
| CI | Verificação por alvo e registro das dependências do pacote |

O build deve funcionar em máquina limpa com dependências e features documentadas. Registre quais bibliotecas estão no pacote, quais são fornecidas pelo sistema e quais entram apenas no ambiente de build.

### 30.2. Dependências nativas

- Os bindings `objc2` usam os frameworks disponibilizados pelo macOS.
- Os bindings `windows` usam as APIs de sistema para captura, áudio e codecs.
- `pipewire` usa `libpipewire` no Linux. O portal e seu backend de compositor são dependências do ambiente de execução do compartilhamento Wayland.
- Ajuste a forma de distribuição do OpenH264, incluindo escolha entre a biblioteca compilada com o aplicativo e a biblioteca fornecida separadamente.
- Mantenha `libopus`, WebRTC APM, ONNX Runtime e FFmpeg restritos às features que realmente exigirem esses backends nativos.
- Confirme as versões de bibliotecas dinâmicas compatíveis e o fallback para hardware indisponível.
- Revise a árvore `cargo tree -e features` por alvo e inspecione as bibliotecas carregadas e os arquivos no pacote.

[Bindgen do sistema Apple](https://github.com/madsmtm/objc2) · [Windows Rust](https://github.com/microsoft/windows-rs) · [PipeWire Rust](https://pipewire.pages.freedesktop.org/pipewire-rs/pipewire/) · [OpenH264](https://github.com/cisco/openh264)

### 30.3. macOS

- Gerar application bundle `.app`.
- Usar os frameworks fornecidos pelo sistema e listar a versão mínima avaliada.
- Distribuir bibliotecas nativas necessárias.
- Configurar Info.plist.
- Configurar permissões de câmera e microfone.
- Configurar entitlements aplicáveis.
- Configurar code signing.
- Configurar notarização.
- Validar Apple Silicon.
- Validar Intel, se suportado.
- Gerar DMG ou instalador quando necessário.

### 30.4. Windows

- Fixar o target MSVC adotado e avaliar a disponibilidade de Media Foundation no Windows mínimo suportado.
- Exercitar Windows Graphics Capture com escala e múltiplos monitores.
- Distribuir DLLs das dependências.
- Distribuir runtimes necessários.
- Configurar assinatura de código quando aplicável.
- Gerar instalador.
- Validar instalação em máquina limpa.
- Validar atualização da aplicação.
- Validar desinstalação.

### 30.5. Linux

Avaliar formatos de distribuição:

- AppImage.
- Flatpak.
- DEB.
- RPM.

Validar:

- Dependências de sistema.
- Compatibilidade de glibc.
- Dependências de GPU e windowing exigidas pela revisão GPUI.
- PipeWire.
- XDG Desktop Portal.
- Acesso a dispositivos.
- Integração com Wayland.
- Integração com X11.
- Restrições de sandbox.
- Disponibilidade de hardware acceleration.

Não assumir que um único pacote Linux funcionará automaticamente em
todas as distribuições e configurações.

---

## 31. Licenciamento

A arquitetura deve priorizar bibliotecas open-source e evitar
dependências comerciais desnecessárias.

Entretanto, open-source não significa ausência de obrigações legais
ou ausência de custos em qualquer cenário de distribuição.

| Tecnologia | Licenciamento geral a verificar |
|---|---|
| GPUI | Conferir a licença da revisão fixada e dos componentes auxiliares |
| CPAL, nokhwa, ashpd e pipewire-rs | Conferir crates e dependências nativas usadas por alvo |
| `hayro` e `resvg` | Conferir licenças das versões e dependências |
| OpenH264 | Conferir licença do código e condições dos binários utilizados |
| Rust | MIT / Apache-2.0 |
| rtc | Licença do repositório e versão selecionados |
| FFmpeg | LGPL ou GPL, conforme configuração |
| libopus | BSD |
| wgpu | MIT / Apache-2.0 |
| ONNX Runtime | MIT |
| ort | Licença da versão selecionada |
| WebRTC APM | Licenças dos componentes e distribuição utilizados |
| Sonora | Licença da versão selecionada |
| libyuv | BSD |
| SQLite | Public Domain |

### 31.1. Pontos de atenção

- Verificar a licença de cada biblioteca incluída no artefato do alvo.
- Verificar condições de distribuição LGPL.
- Verificar requisitos de linkagem e substituição de bibliotecas.
- Verificar configurações de build do FFmpeg.
- Verificar componentes GPL habilitados.
- Não habilitar componentes incompatíveis com a distribuição desejada.
- Verificar possíveis obrigações relacionadas a patentes de codecs.
- Verificar licenças dos modelos de segmentação.
- Verificar licenças dos assets.
- Verificar dependências transitivas.
- Gerar inventário de dependências.
- Gerar avisos de licenciamento necessários.

Não assumir que H.264 ou HEVC são livres de obrigações relacionadas
a patentes apenas porque existe um encoder open-source.

A análise definitiva de licenciamento deve considerar as versões,
configurações, jurisdições e condições reais de distribuição.

---

## 32. Estratégia de testes

### 32.1. Testes unitários

Validar:

- Gerenciamento de estado.
- Ciclo de vida de sessões.
- Gerenciamento de dispositivos.
- Seleção de dispositivos.
- Conversões de formatos.
- Gerenciamento de timestamps.
- Controle de filas.
- Backpressure.
- Cálculo de RMS.
- Cálculo de dBFS.
- Gerenciamento de tracks.
- Políticas de reconexão.
- Controle adaptativo de qualidade.

### 32.2. Testes de integração

Validar:

- Ações, foco e estado Rust dentro do GPUI.
- Seletores, permissões, formatos e sessões dos adaptadores por SO.
- Captura de vídeo até encoder e preview.
- CPAL, buffers SPSC e processamento de voz.
- CPAL e reprodução PCM com underrun e troca de dispositivo.
- OpenH264 e codecs nativos com `rtc`.
- `ruopus` e `libopus` com `rtc`, incluindo reprodução cruzada.
- `tract` ou `ort` com shaders de composição `wgpu`.
- Frames `wgpu` e apresentação GPUI com fallback em CPU.
- Encoder e controle de bitrate.
- Decoder e renderização.
- Processamento de áudio e referência AEC.

### 32.3. Testes end-to-end

Validar:

- Entrada em reunião.
- Saída de reunião.
- Chamadas de áudio.
- Chamadas de vídeo.
- Múltiplos participantes.
- Compartilhamento de tela.
- Compartilhamento de janela.
- Troca de microfone.
- Troca de câmera.
- Troca de alto-falante.
- Ativação de efeitos.
- Desativação de efeitos.
- Reconexão.
- Recuperação de falhas.
- Estabilidade de chamadas longas.

### 32.4. Testes de interoperabilidade

Validar:

- Negociação WebRTC.
- Compatibilidade de codecs.
- Compatibilidade SDP.
- Compatibilidade RTP.
- Compatibilidade RTCP.
- Conexões STUN.
- Conexões TURN.
- Recuperação de pacotes.
- Controle de congestionamento.
- Simulcast, quando suportado.
- Reconexão ICE.
- Integração com servidor remoto.
- Integração com Microsoft Teams, quando aplicável.

### 32.5. Testes visuais

Compare a implementação desktop com os critérios de interface e comportamento definidos para este crate.

Validar:

- Tipografia.
- Fontes.
- Tamanhos.
- Espaçamentos.
- Alinhamentos.
- Ícones.
- Cores.
- Temas.
- Densidade visual.
- Componentes.
- Popovers.
- Tooltips.
- Menus.
- Previewers.
- Grid de participantes.
- Interface de pré-ingresso.
- Interface de reuniões.
- Estados interativos.
- Comportamento responsivo.

A migração tecnológica não autoriza simplificar a interface ou remover
funcionalidades existentes.

---

## 33. Bibliotecas e documentação de referência

### GPUI, captura e conteúdo nativo

- Janelas, elementos, entidades e ligação de ações. [GPUI](https://gpui.rs/examples/)
- Desenho de imagens e ciclo de vida do atlas. [GPUI Window](https://docs.rs/gpui/latest/gpui/struct.Window.html)
- Implementação de `paint_surface` no macOS na revisão do GPUI 0.2.2. [Zed](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/crates/gpui/src/window.rs)
- Captura de câmera multiplataforma. [nokhwa](https://github.com/l1npengtul/nokhwa)
- Bindings para câmera, tela e codec no macOS. [AVFoundation](https://docs.rs/objc2-av-foundation/) · [ScreenCaptureKit](https://docs.rs/objc2-screen-capture-kit/) · [VideoToolbox](https://docs.rs/objc2-video-toolbox/)
- Captura de janela e monitor no Windows. [Windows Graphics Capture](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture) · [windows-capture](https://github.com/NiiightmareXD/windows-capture)
- Protocolo de seleção e acesso a frames no Linux. [Portal ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) · [ashpd](https://docs.rs/ashpd/latest/ashpd/desktop/screencast/) · [pipewire](https://pipewire.pages.freedesktop.org/pipewire-rs/pipewire/)
- IO de áudio e resampling. [CPAL](https://github.com/RustAudio/cpal) · [rubato](https://docs.rs/rubato/) · [ringbuf](https://docs.rs/ringbuf/)
- Conteúdo de anexos. [hayro](https://docs.rs/hayro/) · [image](https://docs.rs/image/) · [resvg](https://docs.rs/resvg/) · [Symphonia](https://docs.rs/symphonia/)

### Rust e integração

- [Rust](https://www.rust-lang.org/)

- [Tokio](https://tokio.rs/)

- Bindings de plataforma. [objc2](https://github.com/madsmtm/objc2) · [windows-rs](https://github.com/microsoft/windows-rs)
- Device Code flow para login desktop. [RFC 8628](https://www.rfc-editor.org/rfc/rfc8628) · [Microsoft Entra](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code)

### WebRTC

- [rtc](https://github.com/webrtc-rs/rtc)

- [webrtc](https://github.com/webrtc-rs/webrtc)

- [WebRTC](https://webrtc.org/)

- [WebRTC Audio Processing](https://webrtc.googlesource.com/src/+/refs/heads/main/modules/audio_processing/)

### Processamento de áudio

- Codec Rust e referência nativa. [ruopus](https://docs.rs/ruopus/) · [libopus](https://opus-codec.org/)
- Binding do processador de áudio C++. [WebRTC APM](https://docs.rs/crate/webrtc-audio-processing/latest)

- [Sonora](https://github.com/dignifiedquire/sonora)

- [Opus](https://opus-codec.org/)

- [RNNoise, alternativa especializada](https://github.com/xiph/rnnoise)

### Processamento de vídeo

- H.264 de software e hardware. [openh264](https://docs.rs/openh264/) · [VideoToolbox](https://docs.rs/objc2-video-toolbox/) · [Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder) · [FFmpeg HWContext](https://ffmpeg.org/doxygen/trunk/hwcontext_8h.html)
- AV1 e VP8/VP9. [rav1e](https://github.com/xiph/rav1e) · [rav1d](https://github.com/memorysafety/rav1d) · [libvpx](https://github.com/webmproject/libvpx)

- [FFmpeg](https://ffmpeg.org/)

- [ffmpeg-next](https://crates.io/crates/ffmpeg-next)

- [libyuv](https://chromium.googlesource.com/libyuv/libyuv/)

### GPU e inteligência artificial

- Inferência ONNX em Rust. [tract](https://github.com/sonos/tract)

- [wgpu](https://github.com/gfx-rs/wgpu)

- [ONNX Runtime](https://onnxruntime.ai/)

- [ort](https://github.com/pykeio/ort)

### Observabilidade

- [tracing](https://github.com/tokio-rs/tracing)

- [OpenTelemetry Rust](https://github.com/open-telemetry/opentelemetry-rust)

---

## 34. Stack final consolidada

| Categoria | Tecnologia principal |
|---|---|
| Framework desktop | GPUI |
| Interface gráfica | GPUI |
| Linguagem da interface | Rust |
| Componentes interativos | Componentes GPUI |
| Layouts | Layout GPUI |
| Renderização gráfica | Renderer GPU do GPUI |
| Abstração gráfica | Backend da revisão GPUI e `wgpu` para efeitos |
| Ícones vetoriais | SVG GPUI / `resvg` |
| Preview PDF | `hayro` e preview GPUI |
| Imagens e GIFs | Assets GPUI + `image` |
| Captura multimídia | `native-media-engine` e adaptadores nativos por plataforma |
| Gerenciamento de dispositivos | Portas de dispositivo do `native-media-engine` |
| Captura de câmera | `VideoIoService` e adaptadores do `native-media-engine` |
| Captura de microfone | `CallAudioPort` e adaptadores do `native-media-engine` |
| Reprodução de áudio | Serviços de áudio do `native-media-engine` |
| Captura de tela | `VideoIoService` e adaptadores do `native-media-engine` |
| Captura de janela | `VideoIoService` e adaptadores do `native-media-engine` |
| Renderização de vídeo | Elemento de vídeo GPUI e fila de apresentação |
| Integração com a apresentação | Entidades, ações e estado tipado Rust |
| Core da aplicação | Rust |
| Runtime assíncrono | Tokio |
| Comunicação HTTP | Reqwest |
| Comunicação WebSocket | Tokio Tungstenite |
| Persistência local | Adapter RocksDB; arquivos de bancos anteriores são ignorados |
| Comunicação WebRTC | rtc / webrtc-rs |
| Encoding e decoding de vídeo | OpenH264 e backends nativos para H.264 |
| Demux, mux e codecs adicionais | `ffmpeg-next` se necessário |
| Encoding e decoding de áudio | `libopus` via `opus`. `ruopus` como candidato Rust |
| Conversão de formatos | `yuv` ou shaders WGSL |
| Resampling de áudio | `rubato` |
| Cancelamento de eco | WebRTC APM / Sonora |
| Supressão de ruído | WebRTC APM / Sonora |
| Controle automático de ganho | WebRTC APM / Sonora |
| Inferência de modelos | `ort` com provider acelerado validado. `tract` como referência e fallback em CPU |
| Runtime ONNX via binding | `ort`, quando selecionado |
| Segmentação de pessoas | Modelo ONNX especializado |
| Processamento de vídeo GPU | wgpu |
| Desfoque de fundo | `tract` ou `ort` + `wgpu` |
| Substituição de fundo | `tract` ou `ort` + `wgpu` |
| Shaders de mídia | WGSL no pipeline `wgpu` |
| Logs | tracing |
| Instrumentação | OpenTelemetry, quando necessário |
| Build Rust | Cargo |
| Build nativo | CMake / Ninja |
| Integrações específicas | APIs nativas apenas quando necessárias |

---

## 35. Diagrama definitivo da arquitetura

```mermaid
flowchart TD
    subgraph PRESENTATION["Presentation Layer"]
        VIEWS["Views Rust"]
        QUICK["GPUI"]
        CONTROLS["Componentes GPUI"]
        PDF["`hayro`"]
        SCENE["Renderer GPU do GPUI"]

        VIEWS --> QUICK
        CONTROLS --> QUICK
        PDF --> QUICK
        QUICK --> SCENE
    end

    subgraph BRIDGE["Native Integration"]
        ADAPTER["Entidades e ações GPUI"]
        STATE["Contextos, observadores e estado tipado"]
        NATIVE["Minimal C++ Adapters"]

        ADAPTER <--> STATE
        ADAPTER <--> NATIVE
    end

    PRESENTATION <--> BRIDGE

    subgraph RUST["Rust Application Core"]
        CORE["Application State"]
        CHAT["Chat"]
        CALENDAR["Calendar"]
        AUTH["Authentication"]
        STORAGE["Storage"]
        SYNC["Synchronization"]
        MEETING["Meeting Controller"]
        SIGNALING["Signaling Adapter"]
        DIAGNOSTICS["Diagnostics"]

        CORE --> CHAT
        CORE --> CALENDAR
        CORE --> AUTH
        CORE --> STORAGE
        CORE --> SYNC
        CORE --> MEETING

        MEETING --> SIGNALING
        MEETING --> DIAGNOSTICS
    end

    BRIDGE <--> RUST

    MEETING --> ORCHESTRATION["Media Orchestration"]

    subgraph CAPTURE["Captura por APIs da plataforma"]
        CAMERA["nokhwa / câmera nativa"]
        MIC["CPAL input stream"]
        SCREEN["Backend nativo de monitor"]
        WINDOW["Backend nativo de janela"]
        DEVICES["Enumeração CPAL, câmera e APIs nativas"]
    end

    ORCHESTRATION <--> CAPTURE

    subgraph VIDEO["Video Processing"]
        ONNX["Inferência ONNX (tract ou ort)"]
        WGPU["wgpu"]
        YUV["Format Conversion"]
        VIDEO_CODEC["H.264 nativo ou OpenH264"]

        ONNX --> WGPU
        WGPU --> YUV
        YUV --> VIDEO_CODEC
    end

    subgraph AUDIO["Audio Processing"]
        RESAMPLE["Resampling"]
        APM["WebRTC APM / Sonora"]
        OPUS["libopus via opus"]

        RESAMPLE --> APM
        APM --> OPUS
    end

    CAMERA --> VIDEO
    SCREEN --> VIDEO
    WINDOW --> VIDEO

    MIC --> AUDIO

    subgraph RTC["WebRTC Protocol Stack"]
        WEBRTC["WebRTC.rs"]
        ICE["ICE / STUN / TURN"]
        SECURE["DTLS / SRTP"]
        RTP["RTP / RTCP"]
        DATA["Data Channels"]

        WEBRTC --> ICE
        WEBRTC --> SECURE
        WEBRTC --> RTP
        WEBRTC --> DATA
    end

    VIDEO <--> WEBRTC
    AUDIO <--> WEBRTC

    subgraph PLAYBACK["Saídas de vídeo GPUI e áudio CPAL"]
        VIDEO_SINK["Entrega de frames por handle"]
        VIDEO_OUTPUT["Elemento de vídeo GPUI"]
        AUDIO_SINK["CPAL output stream"]

        VIDEO_SINK --> VIDEO_OUTPUT
    end

    VIDEO --> VIDEO_SINK
    AUDIO --> AUDIO_SINK

    AUDIO_SINK --> APM

    VIDEO_OUTPUT --> QUICK

    WEBRTC <--> SERVER["Remote Media Infrastructure / SFU"]

    SIGNALING <--> SERVICES["Remote Signaling Services"]

    subgraph PLATFORM["Native Platform Services"]
        MAC["macOS"]
        WIN["Windows"]
        LINUX["Linux"]
    end

    PLATFORM <--> CAPTURE
    PLATFORM <--> PLAYBACK
```

---

## 36. Fluxo completo de uma reunião

```mermaid
sequenceDiagram
    participant UI as Interface GPUI
    participant MC as Meeting Controller
    participant MEDIA_IO as CPAL, nokhwa e captura do SO
    participant SIG as Signaling Adapter
    participant RTC as rtc
    participant PROC as Processing Pipeline
    participant CODEC as H.264 e Opus
    participant SERVER as Remote Services

    UI->>MC: Join meeting

    MC->>MEDIA_IO: Validate devices and permissions

    MEDIA_IO-->>MC: Device availability

    MC->>SIG: Initialize meeting session

    SIG->>SERVER: Authenticate and negotiate meeting

    SERVER-->>SIG: Session information

    SIG-->>MC: Meeting configuration

    MC->>RTC: Initialize peer connection

    RTC->>SERVER: Negotiate media transport

    SERVER-->>RTC: Connection established

    MC->>MEDIA_IO: Start selected capture devices

    MEDIA_IO->>PROC: Raw video frames and PCM

    PROC->>CODEC: Processed media

    CODEC->>RTC: Encoded media

    RTC->>SERVER: Send media

    SERVER->>RTC: Receive remote media

    RTC->>CODEC: Encoded remote frames

    CODEC->>MEDIA_IO: Entregar PCM decodificado para a saída CPAL

    CODEC->>UI: Publicar referência do frame para o elemento GPUI

    UI->>MC: Leave meeting

    MC->>MEDIA_IO: Stop capture and playback

    MC->>RTC: Close connection

    MC->>SIG: Leave remote session

    MC->>PROC: Release processing resources

    MC-->>UI: Meeting ended
```

Este diagrama é conceitual.

A ordem exata da autenticação, negociação e inicialização deve respeitar
o protocolo remoto e as APIs selecionadas.

---

## 37. Critérios obrigatórios de aceite

### 37.1. Arquitetura

- [ ] Não utilizar WebView.
- [ ] Não utilizar Chromium.
- [ ] Não utilizar Electron.
- [ ] Não utilizar Tauri no novo aplicativo.
- [ ] Confirmar os artefatos GPUI sem dependências de Qt, QML, Qt Multimedia, CXX-Qt, Qt WebEngine ou GStreamer.
- [ ] Utilizar Rust como core.
- [ ] Usar views e componentes Rust do GPUI.
- [ ] Usar o renderer GPU do GPUI.
- [ ] Usar CPAL e os adaptadores de captura por SO, com `nokhwa` no caminho portátil de câmera.
- [ ] Utilizar bibliotecas especializadas para processamento.
- [ ] Manter separação clara de responsabilidades.

#### Evidências por build e plataforma

Para cada entrega, registre a versão da aplicação, commit dos backends, recursos Cargo ativos e sistema operacional. Em mídia, registre dispositivo, driver, formato e aceleração efetivamente selecionados.

| Estado | Evidência |
| --- | --- |
| API pesquisada | Documentação do backend e formato esperados |
| Compilado | Artefato gerado para o alvo com suas features registradas |
| Exercitado localmente | Operação observada com mídia e dispositivo reais no alvo |
| Validado com Teams | Sessão real demonstrando o envio, o recebimento ou a ação descrita |

Uma reunião pode comprovar recebimento de tela sem comprovar envio. Uma captura local pode comprovar monitor em Wayland sem comprovar janela. Registre cada direção e cada tipo de fonte.

### 37.2. Dispositivos

- [ ] Enumerar câmeras.
- [ ] Enumerar microfones.
- [ ] Enumerar alto-falantes.
- [ ] Detectar hotplug.
- [ ] Detectar remoção de dispositivos.
- [ ] Permitir troca de dispositivos.
- [ ] Recuperar dispositivos desconectados.
- [ ] Tratar permissões.
- [ ] Encerrar corretamente capturas.

### 37.3. Vídeo

- [ ] Capturar câmera.
- [ ] Exibir preview local.
- [ ] Processar frames.
- [ ] Implementar encoding.
- [ ] Implementar decoding.
- [ ] Transmitir vídeo.
- [ ] Receber vídeo.
- [ ] Renderizar múltiplos participantes.
- [ ] Utilizar hardware acceleration quando disponível.
- [ ] Implementar fallback por software.
- [ ] Implementar controle de bitrate.
- [ ] Implementar filas limitadas.

### 37.4. Áudio

- [ ] Capturar PCM.
- [ ] Reproduzir PCM.
- [ ] Implementar encoding Opus.
- [ ] Implementar decoding Opus.
- [ ] Implementar cancelamento de eco.
- [ ] Implementar supressão de ruído.
- [ ] Implementar controle automático de ganho.
- [ ] Implementar referência de áudio para AEC.
- [ ] Implementar medidores de volume.
- [ ] Implementar gerenciamento de áudio remoto.
- [ ] Implementar sincronização audiovisual.

### 37.5. Compartilhamento de tela

- [ ] Compartilhar monitor.
- [ ] Compartilhar janela.
- [ ] Exibir preview.
- [ ] Permitir seleção da fonte.
- [ ] Permitir alteração da fonte.
- [ ] Suportar câmera simultânea.
- [ ] Gerenciar track independente.
- [ ] Recuperar desconexão de monitor.
- [ ] Tratar fechamento de janela.
- [ ] Implementar captura de áudio do sistema quando suportada.

### 37.6. Efeitos

- [ ] Validar `ort` e o provider acelerado por alvo, com `tract` como referência em CPU.
- [ ] Integrar modelo de segmentação.
- [ ] Integrar wgpu.
- [ ] Implementar desfoque de fundo.
- [ ] Implementar substituição de fundo.
- [ ] Implementar composição de frames.
- [ ] Garantir equivalência entre preview e transmissão.
- [ ] Medir impacto de performance.
- [ ] Implementar fallback quando necessário.

### 37.7. WebRTC

- [ ] Integrar rtc ou webrtc.
- [ ] Validar negociação SDP.
- [ ] Validar ICE.
- [ ] Validar STUN.
- [ ] Validar TURN.
- [ ] Validar DTLS.
- [ ] Validar SRTP.
- [ ] Validar RTP e RTCP.
- [ ] Validar recuperação de pacotes.
- [ ] Validar jitter buffering.
- [ ] Validar controle de congestionamento.
- [ ] Validar reconexão.
- [ ] Validar servidor remoto.
- [ ] Validar interoperabilidade com Microsoft Teams, quando aplicável.

### 37.8. Performance

- [ ] Não bloquear a thread de UI.
- [ ] Entregar mídia por buffers de áudio e handles de frame com ownership explícito.
- [ ] Não serializar frames em JSON.
- [ ] Não converter frames em Base64.
- [ ] Implementar backpressure.
- [ ] Implementar buffer pools quando apropriado.
- [ ] Medir CPU→GPU, GPU→CPU, GPU→GPU e cópias internas na CPU por fronteira, com e sem efeitos.
- [ ] Registrar dispositivo, formato, fallback e p50/p95 de latência junto às medições de cópias.
- [ ] Validar estabilidade de reuniões longas.
- [ ] Comparar desempenho entre alvos GPUI em condições equivalentes.
- [ ] Documentar resultados dos benchmarks.

### 37.9. Multiplataforma

- [ ] Validar macOS.
- [ ] Validar Windows.
- [ ] Validar Linux.
- [ ] Validar Linux X11.
- [ ] Validar Linux Wayland.
- [ ] Validar empacotamento.
- [ ] Validar instalação em ambiente limpo.
- [ ] Documentar limitações específicas por plataforma.

---

## 38. Matriz final de responsabilidades

| Responsabilidade | Implementar do zero? | Solução |
|---|---|---|
| Engine gráfica | Não | GPUI |
| Layouts | Não | Rust e layout GPUI |
| Controles interativos | Não | Componentes GPUI |
| Renderização de PDF | Não | `hayro` |
| Renderização de imagens | Não | GPUI |
| Reprodução de GIFs | Não | Decodificador de GIF e temporização de frames |
| Captura de câmera | Não | Bindings de AVFoundation, Media Foundation e V4L2. `nokhwa` como fallback |
| Captura de microfone | Não | CPAL e backend de entrada do SO |
| Reprodução de áudio | Não | CPAL e mixer Rust |
| Captura de monitor | Adaptar APIs existentes | ScreenCaptureKit, WGC ou XDG Desktop Portal ScreenCast + PipeWire em Wayland |
| Captura de janela | Adaptar APIs existentes | Seletor e backend nativo, conforme capacidade por SO |
| Captura de áudio do sistema | Parcialmente | APIs nativas |
| Enumeração de dispositivos | Não | Enumeração CPAL, câmera e APIs nativas |
| Renderização de vídeo | Não | Elemento de vídeo GPUI e fila de apresentação |
| Protocolo WebRTC | Não | rtc |
| Protocolos criptográficos | Não | rtc |
| Codecs de vídeo | Não | OpenH264, codecs nativos e bindings por necessidade |
| Codec Opus | Não | `libopus` via `opus`, com `ruopus` em avaliação |
| Cancelamento de eco | Não | WebRTC APM / Sonora |
| Supressão de ruído | Não | WebRTC APM / Sonora |
| Controle automático de ganho | Não | WebRTC APM / Sonora |
| Inferência neural | Não | `ort` acelerado por alvo e `tract` em CPU |
| Modelo de segmentação | Preferencialmente não | Modelo existente |
| Efeitos de vídeo | Integração e shaders | wgpu |
| Sinalização do Teams | Integração específica | Implementação existente |
| Gerenciamento de reuniões | Sim | Rust |
| Gerenciamento de estado | Sim | Rust |
| Orquestração multimídia | Sim | Rust |
| Sincronização audiovisual | Integração | RTC + timestamps + buffers |
| Controle adaptativo de qualidade | Integração | RTC + codecs |
| Recuperação de dispositivos | Integração | Eventos do SO e controlador Rust |
| Interface gráfica específica do produto | Sim | Rust |

---

## 39. Riscos técnicos e limitações conhecidas

| Risco | Impacto | Estratégia |
|---|---|---|
| Compatibilidade com Microsoft Teams | Alto | Prova de interoperabilidade antecipada |
| Limitações de captura em Wayland | Alto | Validar PipeWire e XDG Desktop Portal |
| Captura de áudio do sistema | Médio/Alto | Adapters específicos por plataforma |
| Maturidade de rtc | Médio/Alto | Validar versão e funcionalidades |
| Jitter buffering incompleto | Alto | Avaliar componente especializado |
| Interoperabilidade do renderer GPUI e `wgpu` | Alto | Implementar e medir integração |
| Compartilhamento de superfícies entre captura, efeitos, codecs e renderer | Alto | Prova por plataforma no início, registrando cópias e fallback por fronteira |
| Compatibilidade de codecs | Alto | Testes reais de negociação |
| Hardware acceleration | Médio/Alto | Fallback por software |
| Cancelamento de eco | Alto | Validar referência e alinhamento temporal |
| Distribuição de dependências nativas | Médio/Alto | Build e testes automatizados |
| Licenciamento | Alto | Auditoria de dependências e configuração |
| Regressões durante migração | Alto | Substituição incremental |
| Consumo de memória em reuniões grandes | Alto | Profiling e gerenciamento de recursos |

#### Provas que decidem a sequência da migração

| Decisão | Prova necessária | Efeito na primeira versão |
| --- | --- | --- |
| Login Microsoft por Device Code | Aprovação no navegador padrão, cancelamento, expiração e tokens das audiências existentes | Define o primeiro login e a reautenticação sem navegador incorporado |
| Revisão GPUI | Janela, foco, acessibilidade e apresentação contínua de imagens nas plataformas alvo | Define a API de vídeo disponível e o custo do fallback de CPU |
| Codec H.264 acelerado | Teste com o perfil negociado, queda de hardware e caminho de software | Define os formatos anunciados e o limite inicial de streams |
| Compartilhamento no Linux | Seleção de monitor e janela, revogação e fechamento em um desktop real | Define a cobertura por compositor Wayland |
| Opus e AEC em Rust | Chamada bidirecional com perdas controladas e referência de playback alinhada | Define se `ruopus` e Sonora assumem o caminho padrão ou se há fallback nativo |

O primeiro marco de mídia deve entregar uma chamada observável com áudio bidirecional e vídeo exibido. A prova de importação de superfícies corre em paralelo com a chamada base para orientar as escolhas de captura, codec e renderer. Efeitos entram depois de medir esse percurso.

### 39.1. Decisões ainda dependentes de investigação

- Utilizar rtc diretamente ou a camada assíncrona webrtc.
- Confirmar empacotamento do WebRTC APM por alvo e os resultados de Sonora como opção Rust.
- Selecionar modelo de segmentação de pessoas.
- Selecionar execution providers do ONNX Runtime.
- Fixar a configuração mínima de FFmpeg para VA-API Linux e habilitar demuxers e muxers conforme a cobertura de anexos e gravação.
- Definir codecs prioritários.
- Definir versões exatas das bibliotecas.
- Definir estratégias de interoperabilidade GPU.
- Definir estratégia de jitter buffering.
- Definir suporte efetivo a simulcast.
- Definir integrações específicas para compartilhamento de áudio.
- Definir mecanismos compatíveis com o Microsoft Teams.

Não considerar essas decisões definitivamente validadas apenas porque
as bibliotecas possuem APIs relacionadas às funcionalidades desejadas.

---

## 40. Diretrizes finais e inegociáveis

### Não reinventar a roda

Não desenvolver manualmente funcionalidades que já estejam disponíveis
em bibliotecas maduras e adequadas.

Não desenvolver:

- Uma engine gráfica própria.
- Um motor de PDF próprio.
- Um protocolo WebRTC próprio.
- Um codec H.264 próprio.
- Um codec VP8 próprio.
- Um codec VP9 próprio.
- Um codec AV1 próprio.
- Um codec Opus próprio.
- Um algoritmo de cancelamento de eco próprio.
- Um sistema de inferência neural próprio.
- Uma infraestrutura completa de captura por sistema operacional
  quando as APIs nativas e bibliotecas de captura atenderem aos requisitos.

### Responsabilidade do código de mídia

A camada de orquestração integra bibliotecas especializadas e gerencia os recursos da sessão.

O código próprio deve concentrar-se em:

- Integração.
- Orquestração.
- Ciclo de vida.
- Gerenciamento de estado.
- Gerenciamento de recursos.
- Compatibilidade com protocolos remotos.
- Experiência do usuário.
- Performance.
- Recuperação de falhas.

### Não introduzir WebView

Nenhuma funcionalidade deve utilizar WebView como solução alternativa
por conveniência.

Isso inclui:

- Chat.
- Renderização de mensagens.
- Preview de documentos.
- Preview de imagens.
- Renderização de vídeo.
- Videoconferência.
- Compartilhamento de tela.
- Efeitos de vídeo.
- Processamento de áudio.

Links externos podem ser abertos no navegador padrão do sistema
operacional quando necessário.

### Não comprometer a fidelidade visual

A versão GPUI deve cumprir os critérios visuais e funcionais definidos para o próprio produto.

A mudança tecnológica não autoriza:

- Remover componentes.
- Simplificar interações.
- Inventar espaçamentos.
- Inventar layouts.
- Alterar ícones arbitrariamente.
- Reduzir a qualidade dos previewers.
- Eliminar comportamentos existentes.
- Remover funcionalidades por conveniência.

Primeiro atingir paridade funcional e visual.

Depois implementar melhorias justificadas.

### Não declarar sucesso sem evidências

Ao finalizar cada etapa, apresentar:

- Funcionalidades implementadas.
- Funcionalidades substituídas.
- Código antigo removido.
- Dependências introduzidas.
- Dependências eliminadas.
- Limitações encontradas.
- Testes executados.
- Resultados dos testes.
- Resultados de benchmarks.
- Compatibilidade efetivamente validada por sistema operacional.
- Funcionalidades ainda pendentes.
- Riscos técnicos restantes.

Não declarar suporte multiplataforma completo sem testes nas plataformas.

Não declarar zero-copy sem comprovar o compartilhamento efetivo de
recursos e a ausência das cópias que se pretende eliminar.

Não declarar compatibilidade com Microsoft Teams sem validar reuniões
reais utilizando a implementação.

---

## 41. Resumo executivo da arquitetura definitiva

A aplicação será construída com:

- GPUI e componentes Rust do aplicativo.
- CPAL, `rubato` e `ringbuf` para áudio.
- AVFoundation, Media Foundation e V4L2 por bindings Rust, com `nokhwa` no caminho portátil de câmera.
- ScreenCaptureKit, Windows Graphics Capture e portal ScreenCast com PipeWire.
- `image`, `resvg` e `hayro` para imagens, ícones e PDF.
- Rust.
- Tokio.
- rtc / webrtc-rs.
- H.264 via VideoToolbox, Media Foundation e VA-API com `libavcodec`. OpenH264 como referência e fallback de software.
- `libopus` via `opus` e `ruopus` como candidato Rust.
- `ort` para inferência ONNX acelerada por alvo e `tract` como referência em CPU.
- wgpu.
- WebRTC APM como referência de voz e Sonora como candidato Rust.

### Arquitetura simplificada

```mermaid
flowchart TD
    UI["GPUI e Rust"]

    UI <--> BRIDGE["Entidades e ações GPUI"]

    BRIDGE <--> CORE["Rust Core + Tokio"]

    CORE <--> ORCHESTRATION["Media Orchestration"]

    ORCHESTRATION <--> MEDIA_IO["CPAL, nokhwa e captura do SO"]

    MEDIA_IO --> CAPTURE["Camera / Microphone / Screen / Window"]

    ORCHESTRATION <--> VIDEO["`tract` ou `ort` + `wgpu`"]

    ORCHESTRATION <--> AUDIO["WebRTC APM / Sonora"]

    VIDEO <--> CODECS["H.264 nativo ou OpenH264"]
    AUDIO <--> OPUS["libopus via opus"]

    CODECS <--> RTC["WebRTC.rs"]
    OPUS <--> RTC

    RTC <--> SERVER["Remote Media Infrastructure"]

    MEDIA_IO --> OUTPUT["Native Audio / Video Playback"]

    OUTPUT --> UI
```

### Resultado esperado

Uma aplicação desktop:

- Inteiramente nativa.
- Sem WebView.
- Sem Chromium.
- Sem Electron.
- Sem dependência de Tauri.
- Multiplataforma.
- Acelerada por GPU.
- Modular.
- Performática.
- Estável.
- Com baixo consumo de recursos.
- Com videoconferência nativa.
- Com processamento avançado de áudio.
- Com processamento avançado de vídeo.
- Com suporte a compartilhamento de tela.
- Com suporte a efeitos de fundo.
- Com visualização nativa de documentos.
- Com interface consistente com o sistema visual próprio do GPUI.
- Com gerenciamento eficiente de dispositivos.
- Com mecanismos de reconexão.
- Com infraestrutura de observabilidade.
- Com suporte a múltiplos participantes.

A captura, os codecs e o processamento de voz usam adaptadores especializados. A orquestração roda em Rust e a apresentação usa GPUI.

A complexidade inevitável deve permanecer concentrada nos pontos
que realmente diferenciam o produto:

- Experiência do usuário.
- Compatibilidade com Microsoft Teams.
- Gerenciamento de reuniões.
- Qualidade de áudio.
- Qualidade de vídeo.
- Performance.
- Estabilidade.
- Integração entre componentes.

Não reinventar infraestrutura existente.

Utilizar bibliotecas maduras.

Validar tecnicamente todas as decisões.

Construir uma aplicação de qualidade de produção.
