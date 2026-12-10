O Qt Multimedia utiliza FFmpeg como backend padrão na maioria das plataformas desktop. Ele já oferece diversas abstrações multiplataforma prontas.
*Qt 6.12.0+1*

| Funcionalidade | Suporte | API |
| --- | --- | --- |
| Captura de câmera | Nativo | Camera |
| Captura de microfone | Nativo | AudioInput |
| Reprodução de áudio | Nativo | AudioOutput |
| Reprodução de vídeo | Nativo | MediaPlayer |
| Renderização de vídeo | Nativo | VideoOutput |
| Captura de tela | Nativo | ScreenCapture |
| Captura de janela específica | Nativo | WindowCapture |
| Enumeração de dispositivos | Nativo | MediaDevices |
| Gravação de vídeo e áudio | Nativo | MediaRecorder |
| Captura de fotografias | Nativo | ImageCapture |
| Acesso aos frames de vídeo | Nativo | QVideoSink |
| Injeção de frames externos | Nativo | QVideoFrameInput |
| Áudio espacial | Nativo | Qt Spatial Audio |
| Encoding e decoding | Nativo | FFmpeg backend |
| Captura de áudio do sistema | Dependente da plataforma | APIs específicas |
| Desfoque de fundo | Implementação adicional | Shaders / ML |
| Substituição de fundo | Implementação adicional | Segmentação / ML |
| Cancelamento de eco | Engine externa | WebRTC APM, por exemplo |
| Supressão de ruído | Engine externa | RNNoise / WebRTC |
| WebRTC | Engine externa | Native Media Engine |


## 4. Suporte multiplataforma
| Funcionalidade | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Câmera | ✅ | ✅ | ✅ |
| Microfone | ✅ | ✅ | ✅ |
| Reprodução de vídeo | ✅ | ✅ | ✅ |
| Reprodução de áudio | ✅ | ✅ | ✅ |
| Captura de tela | ✅ | ✅ | ⚠️ |
| Captura de janela | ✅ | ✅ | ⚠️ |
| Renderização GPU | ✅ | ✅ | ✅ |
| Seleção de dispositivos | ✅ | ✅ | ✅ |
| Gravação multimídia | ✅ | ✅ | ✅ |

Existe, inclusive, uma biblioteca chamada webrtc, do mesmo projeto, que funciona como uma camada assíncrona sobre o rtc. Eu consideraria utilizá-la com Tokio para reduzir ainda mais a quantidade de infraestrutura que você precisa implementar.
*GitHub+1*
# Arquitetura definitiva — Aplicação Desktop Nativa com Qt/QML e Rust

## 1. Objetivo arquitetural

Eliminar completamente a implementação própria da Native Media Engine, substituindo-a por bibliotecas maduras, especializadas, performáticas e multiplataforma.

A aplicação deve utilizar uma arquitetura inteiramente nativa, sem depender de tecnologias de renderização web.

### Requisitos fundamentais

- Zero WebView.
- Zero Chromium.
- Zero Electron.
- Zero Tauri.
- Zero Qt WebEngine.
- Zero dependência de navegador embutido.
- Zero implementação própria do protocolo WebRTC.
- Zero reimplementação desnecessária de codecs.
- Zero reimplementação de captura multimídia quando o Qt oferecer suporte adequado.

### Exceção limitada — autenticação Microsoft

O requisito de zero WebView aplica-se à interface principal e ao fluxo normal da aplicação. Por decisão explícita do produto, o login Microsoft pode abrir uma janela Qt WebEngine transitória, exclusivamente para autenticação: ela não é incorporada à janela principal, intercepta o callback `nativeclient`, e fecha após concluir ou cancelar o login. Nenhuma tela ou lógica do produto deve ser renderizada nela.
- Rust como linguagem principal do core da aplicação.
- QML como linguagem declarativa da interface gráfica.
- C++ restrito às integrações necessárias com o ecossistema Qt e bibliotecas nativas.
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

A arquitetura não deve possuir mais uma Native Media Engine monolítica, responsável por implementar manualmente toda a infraestrutura multimídia.

Em seu lugar, deve existir uma camada de integração e orquestração entre bibliotecas especializadas.

---

# 2. Stack tecnológica definitiva

## 2.1. Interface gráfica

| Tecnologia | Responsabilidade |
|---|---|
| Qt 6 | Framework desktop multiplataforma |
| Qt Quick | Engine de interface gráfica |
| QML | Componentes, layouts e interfaces declarativas |
| Qt Quick Controls | Controles interativos |
| Qt Quick Layouts | Organização e dimensionamento de layouts |
| Qt Quick Scene Graph | Renderização acelerada por GPU |
| Qt RHI | Abstração de APIs gráficas |
| Qt SVG | Renderização de ícones vetoriais |
| Qt PDF | Renderização de documentos PDF |
| Qt PDF Quick | Visualizadores de PDF integrados ao QML |
| Qt Multimedia | Captura, reprodução e renderização multimídia |
| Qt Shader Tools | Compilação de shaders |
| CXX-Qt | Integração entre Rust, C++ e QML |

## 2.2. Core da aplicação

| Tecnologia | Responsabilidade |
|---|---|
| Rust | Core e lógica de negócio |
| Tokio | Runtime assíncrono |
| Serde | Serialização e desserialização |
| Reqwest | Comunicação HTTP |
| Tokio Tungstenite | Comunicação WebSocket |
| SQLite | Persistência local |
| SQLx | Acesso assíncrono ao banco de dados |
| Tracing | Logs estruturados e instrumentação |
| CXX-Qt | Exposição do core Rust para o Qt/QML |

As bibliotecas auxiliares devem ser avaliadas considerando a implementação existente.

Não substituir bibliotecas ou serviços já funcionais sem justificativa técnica.

## 2.3. Videoconferência e processamento multimídia

| Tecnologia | Responsabilidade |
|---|---|
| Qt Multimedia | Captura de câmera, microfone, tela, janela e reprodução |
| rtc / webrtc-rs | Implementação nativa do protocolo WebRTC em Rust |
| FFmpeg | Encoding, decoding e conversão de formatos |
| ffmpeg-next | Integração entre Rust e FFmpeg |
| libopus | Encoding e decoding de áudio Opus |
| WebRTC APM | Cancelamento de eco, supressão de ruído e controle de ganho |
| Sonora | Alternativa em Rust para processamento de áudio |
| ONNX Runtime | Inferência de modelos e segmentação de pessoas |
| ort | Integração entre Rust e ONNX Runtime |
| wgpu | Processamento de vídeo e efeitos acelerados por GPU |
| libyuv | Conversões eficientes de formatos de pixels, quando necessárias |

Nenhum desses componentes exige WebView, Chromium ou navegador embutido.

---

# 3. WebRTC nativo em Rust

## 3.1. rtc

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

## 3.2. webrtc

Também deve ser avaliada a biblioteca `webrtc`, do mesmo ecossistema.

Repositório:

https://github.com/webrtc-rs/webrtc

Nas versões baseadas no novo rtc, ela oferece uma camada assíncrona de mais alto nível sobre a implementação Sans-I/O.

É necessário verificar a versão selecionada e sua arquitetura efetiva antes de definir a dependência.

## 3.3. Qual utilizar?

| Característica | rtc | webrtc |
|---|---|---|
| Linguagem | Rust | Rust |
| WebView | Não | Não |
| Chromium | Não | Não |
| Nível de abstração | Mais baixo | Mais alto |
| Arquitetura Sans-I/O | Sim | Depende da versão |
| Controle do transporte | Maior | Mais abstraído |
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

IMPORTANTE:

O rtc implementa a pilha de protocolos WebRTC.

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

Essas responsabilidades serão assumidas por Qt Multimedia, FFmpeg,
libopus, ONNX Runtime, wgpu e WebRTC APM.

---

# 4. Matriz completa de funcionalidades

## 4.1. Dispositivos e captura multimídia

| Funcionalidade | Tecnologia | Implementação |
|---|---|---|
| Detecção de câmeras | Qt Multimedia | Nativa |
| Detecção de microfones | Qt Multimedia | Nativa |
| Detecção de alto-falantes | Qt Multimedia | Nativa |
| Hotplug de dispositivos | QMediaDevices | Nativa |
| Seleção de dispositivos | Qt Multimedia | Nativa |
| Captura de câmera | QCamera | Nativa |
| Captura de microfone | QAudioSource | Nativa |
| Captura de monitor | QScreenCapture | Nativa, com ressalvas |
| Captura de janela | QWindowCapture | Nativa, com ressalvas |
| Preview de câmera | QVideoSink / VideoOutput | Nativa |
| Renderização de vídeo remoto | QVideoSink / VideoOutput | Integração |
| Reprodução de áudio remoto | QAudioSink | Integração |
| Reprodução de arquivos de vídeo | QMediaPlayer | Nativa |
| Reprodução de arquivos de áudio | QMediaPlayer | Nativa |
| Controle de volume | Qt Multimedia | Nativa |
| Gravação local | QMediaRecorder | Nativa |
| Permissões de dispositivos | Qt + APIs do SO | Parcial |
| Captura de áudio do sistema | APIs específicas do SO | Complementar |
| Monitoramento do microfone | QAudioSource + RMS/dBFS | Implementação simples |
| Resolução da câmera | QCameraFormat | Nativa |
| FPS da câmera | QCameraFormat | Nativa |
| Seleção de formato de vídeo | QCameraFormat | Nativa |
| Detecção de dispositivos removidos | QMediaDevices | Nativa |
| Reconexão de dispositivos | Qt + Orquestração | Complementar |
| Alteração de dispositivos durante reunião | Qt + Orquestração | Complementar |
| Captura de fotografias | QImageCapture | Nativa |

O Qt oferece APIs de baixo nível para acessar diretamente frames de vídeo
e buffers PCM de áudio.

Não deve existir necessidade de gravar arquivos intermediários para
realizar processamento ou transmissão multimídia.

---

## 4.2. Processamento de vídeo e efeitos

| Funcionalidade | Tecnologia |
|---|---|
| Segmentação de pessoas | ONNX Runtime |
| Detecção de rosto | ONNX Runtime |
| Desfoque de fundo | ONNX Runtime + wgpu |
| Substituição de fundo | ONNX Runtime + wgpu |
| Ajuste de luminosidade | wgpu |
| Ajuste de contraste | wgpu |
| Ajuste de saturação | wgpu |
| Correção de cores | wgpu |
| Espelhamento de câmera | Qt / wgpu |
| Rotação de vídeo | Qt / wgpu |
| Redimensionamento de vídeo | wgpu / FFmpeg |
| Composição de imagens | wgpu |
| Marca d'água | wgpu |
| Filtros personalizados | wgpu |
| Remoção de fundo | ONNX Runtime + wgpu |
| Composição de fundo virtual | ONNX Runtime + wgpu |
| Conversão RGB, NV12 e YUV | FFmpeg / libyuv / wgpu |
| Encoding H.264 | FFmpeg |
| Decoding H.264 | FFmpeg |
| Encoding VP8 | FFmpeg / libvpx |
| Decoding VP8 | FFmpeg |
| Encoding VP9 | FFmpeg / libvpx |
| Decoding VP9 | FFmpeg |
| Encoding AV1 | FFmpeg |
| Decoding AV1 | FFmpeg |
| Encoding acelerado por hardware | FFmpeg + APIs nativas |
| Decoding acelerado por hardware | FFmpeg + APIs nativas |

IMPORTANTE:

ONNX Runtime e wgpu fornecem a infraestrutura necessária para implementar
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
específicos utilizados, não apenas do ONNX Runtime.

---

## 4.3. Processamento de áudio

| Funcionalidade | Tecnologia |
|---|---|
| Captura de áudio | QAudioSource |
| Reprodução de áudio | QAudioSink |
| Cancelamento de eco (AEC3) | WebRTC APM / Sonora |
| Supressão de ruído (NS) | WebRTC APM / Sonora |
| Controle automático de ganho (AGC2) | WebRTC APM / Sonora |
| Filtro passa-altas | WebRTC APM / Sonora |
| Detecção de atividade de voz | VAD dedicado |
| Detecção de silêncio | PCM + VAD |
| Encoding Opus | libopus |
| Decoding Opus | libopus |
| Resampling | FFmpeg libswresample |
| Mixing de áudio | Camada de integração ou biblioteca especializada |
| Indicador de volume | RMS / dBFS |
| Mute / Unmute | Qt + controle da track RTC |
| Sincronização de áudio e vídeo | Pipeline RTC + timestamps |
| Captura de áudio do sistema | APIs específicas do SO |
| Seleção de microfone | Qt Multimedia |
| Seleção de dispositivo de saída | Qt Multimedia |
| Detecção de clipping | Análise PCM |
| Ajuste de volume | Qt Multimedia / processamento PCM |

### WebRTC Audio Processing Module

O WebRTC APM deve ser considerado uma das principais soluções para
processamento avançado de áudio.

Responsabilidades:

- Acoustic Echo Cancellation (AEC).
- Noise Suppression (NS).
- Automatic Gain Control (AGC).
- High Pass Filter.
- Processamento de áudio em tempo real.

O cancelamento de eco precisa receber uma referência do áudio reproduzido
nos alto-falantes.

Não basta processar apenas o áudio capturado pelo microfone.

### Sonora

Sonora é uma alternativa em Rust para funcionalidades do WebRTC Audio
Processing.

Deve ser avaliada considerando:

- Cancelamento de eco.
- Supressão de ruído.
- Controle automático de ganho.
- Qualidade de áudio.
- Performance.
- Maturidade.
- Compatibilidade multiplataforma.
- Estabilidade em chamadas longas.
- Equivalência funcional com WebRTC APM.

A adoção definitiva deve depender de benchmarks e testes reais.

Manter o WebRTC APM tradicional como alternativa caso Sonora não ofereça
a estabilidade ou qualidade necessária.

---

## 4.4. Comunicação em tempo real

| Funcionalidade | Tecnologia |
|---|---|
| WebRTC PeerConnection | rtc / webrtc |
| SDP Offer / Answer | rtc / webrtc |
| ICE | rtc |
| STUN | rtc |
| TURN | rtc |
| DTLS | rtc |
| SRTP | rtc |
| SRTCP | rtc |
| RTP | rtc |
| RTCP | rtc |
| SCTP | rtc |
| Data Channels | rtc |
| NACK | rtc |
| TWCC | rtc |
| Estimativa de largura de banda | rtc, conforme versão |
| Controle de congestionamento | rtc + controle do encoder |
| Jitter buffer | rtc ou componente complementar, conforme versão |
| Estatísticas de conexão | rtc |
| Simulcast | rtc + pipeline de encoding |
| Adaptação dinâmica de bitrate | rtc + FFmpeg |
| Renegociação de conexão | rtc |
| Packetização RTP | rtc |
| Depacketização RTP | rtc |
| Recuperação de pacotes | rtc + interceptors |
| Solicitação de keyframes | rtc + encoder |
| Sinalização | WebSocket / protocolo existente |
| Reconexão de reuniões | Camada de orquestração |
| Gerenciamento de participantes | Meeting Controller |
| Gerenciamento de tracks | rtc + Meeting Controller |
| Múltiplos streams de vídeo | rtc + pipeline de decoding |
| Compartilhamento de tela | Qt Multimedia + rtc |
| Compartilhamento de janela | Qt Multimedia + rtc |

A cobertura de cada funcionalidade deve ser validada na versão exata
do rtc ou webrtc selecionada.

Não assumir que a simples presença de uma API significa que todo o
comportamento está implementado ou está pronto para produção.

Registrar um codec no rtc não significa que a biblioteca implementa
o encoder e decoder desse codec.

Por isso, FFmpeg e libopus continuam necessários nesta arquitetura.

---

## 4.5. Interface gráfica e renderização de conteúdo

| Funcionalidade | Tecnologia |
|---|---|
| Renderização de interface | Qt Quick |
| Componentes declarativos | QML |
| Animações | Qt Quick |
| Popovers | Qt Quick Controls |
| Tooltips | Qt Quick Controls |
| Menus contextuais | Qt Quick Controls |
| Virtualização de mensagens | ListView / Models / Delegates |
| Renderização de imagens | Qt Quick Image |
| GIFs animados | AnimatedImage |
| Pausar e retomar GIFs | AnimatedImage |
| Preview de imagens | Qt Quick |
| Zoom e pan de imagens | Qt Quick |
| Renderização de SVG | Qt SVG |
| Preview de PDF | Qt PDF Quick |
| Renderização de vídeos | VideoOutput |
| Reprodução de áudio | Qt Multimedia |
| Reprodução de vídeos | Qt Multimedia |
| Renderização de texto formatado | Qt Quick Text |
| Syntax highlighting | Biblioteca especializada integrada ao Qt |
| Temas claro e escuro | QML + Design Tokens |
| Drag and drop | Qt Quick |
| Clipboard | Qt GUI |
| Notificações nativas | Qt + APIs específicas do SO |
| Janelas independentes | Qt Quick Window |
| Grid de participantes | Qt Quick |
| Picture-in-Picture | Qt Quick Window + implementação complementar |
| Atalhos de teclado | Qt Quick |
| Acessibilidade | Qt Accessibility |

Todos os componentes devem ser implementados com fidelidade visual à
versão Tauri/React existente.

A ausência de WebView não autoriza simplificar a experiência visual
ou os comportamentos da interface.

---

# 5. Arquitetura de alto nível

```mermaid
flowchart TD
    UI["Presentation Layer<br/>Qt Quick + QML"]

    UI --> BRIDGE["CXX-Qt / C++ Bridge"]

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
        ORCHESTRATION --> QT_MEDIA["Qt Multimedia"]

        QT_MEDIA --> CAMERA["Camera"]
        QT_MEDIA --> MIC["Microphone"]
        QT_MEDIA --> SCREEN["Screen Capture"]
        QT_MEDIA --> WINDOW["Window Capture"]
        QT_MEDIA --> SPEAKER["Audio Playback"]
        QT_MEDIA --> VIDEO["Video Rendering"]

        ORCHESTRATION --> VIDEO_PROCESSING["Video Processing"]
        ORCHESTRATION --> AUDIO_PROCESSING["Audio Processing"]

        VIDEO_PROCESSING --> ONNX["ONNX Runtime"]
        VIDEO_PROCESSING --> WGPU["wgpu"]
        VIDEO_PROCESSING --> YUV["libyuv - opcional"]

        AUDIO_PROCESSING --> APM["WebRTC APM / Sonora"]

        VIDEO_PROCESSING --> VIDEO_CODEC["FFmpeg"]
        AUDIO_PROCESSING --> AUDIO_CODEC["libopus"]

        VIDEO_CODEC <--> RTC["rtc / webrtc-rs"]
        AUDIO_CODEC <--> RTC
    end

    RTC <--> SERVER["Remote Server / SFU"]
    SIGNALING <--> SERVER
```

---

# 6. Arquitetura em camadas

## 6.1. Presentation Layer

Tecnologias:

- Qt Quick.
- QML.
- Qt Quick Controls.
- Qt Quick Layouts.
- Qt Quick Scene Graph.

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

A camada QML não deve ser responsável por:

- Processamento de frames.
- Encoding de vídeo.
- Decoding de vídeo.
- Processamento PCM.
- Comunicação WebRTC de baixo nível.
- Execução de inferência de modelos.
- Operações pesadas de CPU.
- Processamento contínuo de mídia.

---

## 6.2. Qt Bridge Layer

Tecnologias:

- CXX-Qt.
- CXX.
- C++.
- QObject.
- QAbstractItemModel.
- Qt Signals and Slots.

Responsabilidades:

- Expor estados Rust para QML.
- Expor métodos Rust para QML.
- Encaminhar eventos.
- Sincronizar propriedades.
- Expor modelos de dados.
- Integrar objetos Qt ao Rust.
- Gerenciar referências nativas.
- Integrar QVideoFrame e QVideoSink.
- Integrar QAudioSource e QAudioSink.
- Garantir thread safety.
- Respeitar o ciclo de vida dos objetos Qt.

Não trafegar frames de vídeo ou buffers PCM pela camada JavaScript
do QML.

Utilizar integração nativa diretamente entre os componentes envolvidos.

---

## 6.3. Application Core

Tecnologias:

- Rust.
- Tokio.
- Serde.
- Reqwest.
- SQLite.
- SQLx.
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

## 6.4. Media Orchestration Layer

Esta camada substitui a Native Media Engine própria.

Não deve ser uma nova implementação monolítica da engine anterior
com outro nome.

Deve ser uma camada relativamente enxuta, responsável exclusivamente por
integrar bibliotecas existentes e coordenar o ciclo de vida da mídia.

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
- Captura de câmera que já exista no Qt.
- Captura de microfone que já exista no Qt.
- Renderização de vídeo que já exista no Qt.
- Cancelamento de eco do zero.
- Algoritmos de supressão de ruído do zero.
- Inferência neural do zero.

---

# 7. Arquitetura de captura multimídia

```mermaid
flowchart LR
    subgraph DEVICES["Dispositivos"]
        CAMERA["Camera"]
        MICROPHONE["Microphone"]
        SCREEN["Monitor"]
        WINDOW["Window"]
    end

    subgraph QT["Qt Multimedia"]
        QCAMERA["QCamera"]
        AUDIO_SOURCE["QAudioSource"]
        SCREEN_CAPTURE["QScreenCapture"]
        WINDOW_CAPTURE["QWindowCapture"]
        VIDEO_SINK["QVideoSink"]
    end

    CAMERA --> QCAMERA
    MICROPHONE --> AUDIO_SOURCE
    SCREEN --> SCREEN_CAPTURE
    WINDOW --> WINDOW_CAPTURE

    QCAMERA --> VIDEO_SINK
    SCREEN_CAPTURE --> VIDEO_SINK
    WINDOW_CAPTURE --> VIDEO_SINK

    VIDEO_SINK --> VIDEO_PIPELINE["Video Pipeline"]
    AUDIO_SOURCE --> AUDIO_PIPELINE["Audio Pipeline"]

    VIDEO_PIPELINE --> RTC["rtc"]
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

# 8. Pipeline de envio de vídeo

```mermaid
flowchart TD
    CAPTURE["QCamera / QScreenCapture / QWindowCapture"]

    CAPTURE --> SINK["QVideoSink"]

    SINK --> FRAME["QVideoFrame"]

    FRAME --> EFFECTS{"Efeitos ativados?"}

    EFFECTS -->|Sim| INFERENCE["ONNX Runtime"]
    EFFECTS -->|Não| RAW["Frame original"]

    INFERENCE --> MASK["Segmentation Mask"]
    MASK --> GPU["wgpu / GPU Processing"]
    FRAME --> GPU

    GPU --> PROCESSED["Processed Frame"]
    RAW --> PROCESSED

    PROCESSED --> PREVIEW["Local Preview"]
    PROCESSED --> ENCODER["FFmpeg Encoder"]

    PREVIEW --> QT_VIDEO["Qt Quick VideoOutput"]

    ENCODER --> BITSTREAM["Encoded Video"]

    BITSTREAM --> RTC["rtc / WebRTC"]

    RTC --> RTP["RTP Packetization"]
    RTP --> TRANSPORT["SRTP / Transport"]

    TRANSPORT --> SERVER["Remote Server / SFU"]
```

## Responsabilidades do pipeline

1. Capturar o frame utilizando Qt Multimedia.
2. Obter o frame através de QVideoSink.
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

### Regra fundamental

O preview local deve receber o mesmo conteúdo processado que será
transmitido aos demais participantes, exceto ajustes exclusivamente
visuais e intencionais, como espelhamento local.

Não implementar efeitos que sejam aplicados apenas visualmente no QML,
mas que não estejam presentes no vídeo transmitido.

---

# 9. Pipeline de recebimento de vídeo

```mermaid
flowchart TD
    SERVER["Remote Server / SFU"]

    SERVER --> RTC["rtc / WebRTC"]

    RTC --> SRTP["SRTP Processing"]

    SRTP --> RTP["RTP Processing"]

    RTP --> BUFFER["Jitter Buffer / Reordering"]

    BUFFER --> DEPACKETIZER["Depacketization"]

    DEPACKETIZER --> BITSTREAM["Encoded Video Frame"]

    BITSTREAM --> DECODER["FFmpeg Decoder"]

    DECODER --> HARDWARE{"Hardware acceleration available?"}

    HARDWARE -->|Sim| GPU_FRAME["Hardware-backed Frame"]
    HARDWARE -->|Não| CPU_FRAME["Software-decoded Frame"]

    GPU_FRAME --> QVIDEOFRAME["QVideoFrame"]
    CPU_FRAME --> QVIDEOFRAME

    QVIDEOFRAME --> SINK["QVideoSink"]

    SINK --> OUTPUT["Qt Quick VideoOutput"]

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

O compartilhamento direto de frames ou texturas de hardware com o Qt
depende da compatibilidade entre os backends e precisa ser validado.

---

# 10. Pipeline de envio de áudio

```mermaid
flowchart TD
    MICROPHONE["Microphone"]

    MICROPHONE --> SOURCE["QAudioSource"]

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

    VAD --> ENCODER["libopus Encoder"]

    ENCODER --> RTC["rtc"]

    RTC --> SERVER["Remote Server / SFU"]
```

A ordem exata de processamento deve respeitar a API e os mecanismos
internos da biblioteca de processamento de áudio selecionada.

O encoder não deve depender exclusivamente de uma classificação VAD
para funcionar. DTX e políticas de silêncio devem ser integrados de
acordo com o codec e o protocolo.

---

# 11. Pipeline de recebimento de áudio

```mermaid
flowchart TD
    SERVER["Remote Server / SFU"]

    SERVER --> RTC["rtc"]

    RTC --> RTP["RTP Audio Packets"]

    RTP --> BUFFER["Audio Jitter Buffer"]

    BUFFER --> DECODER["libopus Decoder"]

    DECODER --> PCM["Decoded PCM"]

    PCM --> RESAMPLE["Resampling"]

    RESAMPLE --> MIXER["Audio Mixer"]

    MIXER --> VOLUME["Volume Control"]

    VOLUME --> SINK["QAudioSink"]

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

# 12. Pipeline de compartilhamento de tela

```mermaid
flowchart TD
    USER["User selects monitor or window"]

    USER --> SOURCE{"Capture Source"}

    SOURCE -->|Monitor| SCREEN["QScreenCapture"]
    SOURCE -->|Window| WINDOW["QWindowCapture"]

    SCREEN --> SINK["QVideoSink"]
    WINDOW --> SINK

    SINK --> FRAME["QVideoFrame"]

    FRAME --> SCALE["Scaling / Format Conversion"]

    SCALE --> PREVIEW["Local Screen Share Preview"]

    SCALE --> ENCODER["FFmpeg Encoder"]

    ENCODER --> RTC["rtc Screen Share Track"]

    RTC --> SERVER["Remote Server / SFU"]
```

O compartilhamento de tela deve possuir um pipeline independente da câmera.

Requisitos:

- Compartilhamento de monitor inteiro.
- Compartilhamento de janela específica
- Destruição segura de recursos GPU.
- Liberação de dispositivos de captura.
- Liberação de dispositivos de reprodução.
- Encerramento de conexões de rede.
- Encerramento de workers.
- Gerenciamento de modelos ONNX.
- Gerenciamento de recursos associados a participantes remotos.

## 19.1. Ciclo de vida das sessões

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

Não permitir que componentes QML sejam responsáveis diretamente pelo
ciclo de vida dos recursos multimídia.

A interface deve apenas consumir o estado e solicitar operações ao
controller responsável.

## 19.2. Gerenciamento de memória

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

### Estratégia de backpressure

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

# 20. Gerenciamento de múltiplos participantes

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

    DECODER1 --> SINK1["QVideoSink A"]
    DECODER2 --> SINK2["QVideoSink B"]
    DECODER3 --> SINK3["QVideoSink C"]
    DECODER4 --> SINK4["QVideoSink Screen"]

    SINK1 --> GRID["Qt Quick Participant Grid"]
    SINK2 --> GRID
    SINK3 --> GRID
    SINK4 --> GRID
```

## 20.1. Gerenciamento de tracks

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

## 20.2. Otimização do grid de participantes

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

## 20.3. Active speaker detection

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

# 21. Controle adaptativo de qualidade

A aplicação deve adaptar dinamicamente a qualidade da mídia de acordo
com as condições reais de execução.

## 21.1. Métricas consideradas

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

## 21.2. Pipeline de controle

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

## 21.3. Degradação controlada de qualidade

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

# 22. Compatibilidade com Microsoft Teams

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

## 22.1. Arquitetura proposta

```mermaid
flowchart TD
    UI["Qt Quick Meeting UI"]

    UI --> MEETING["Rust Meeting Controller"]

    MEETING --> AUTH["Authentication Services"]

    MEETING --> SIGNALING["Teams Signaling Adapter"]

    MEETING --> PARTICIPANTS["Participant Management"]

    MEETING --> TRACKS["Media Track Management"]

    SIGNALING <--> TEAMS["Microsoft Teams Services"]

    TRACKS <--> RTC["rtc / webrtc-rs"]

    RTC <--> MEDIA_SERVER["Remote Media Infrastructure"]

    TRACKS <--> PIPELINE["Media Integration Pipeline"]
```

## 22.2. Estratégia obrigatória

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

# 23. Reconexão e recuperação de falhas

A arquitetura deve ser resiliente a mudanças no ambiente do usuário.

## 23.1. Cenários obrigatórios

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

## 23.2. Fluxo de recuperação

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

# 24. Segurança e privacidade

A aplicação deve respeitar as permissões e mecanismos de segurança
de cada sistema operacional.

## 24.1. Dispositivos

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

## 24.2. Comunicação

- Utilizar mecanismos de segurança oferecidos pelo rtc.
- Utilizar DTLS e SRTP conforme negociação WebRTC.
- Utilizar TLS para serviços de sinalização.
- Validar certificados.
- Não desativar validação TLS.
- Não implementar algoritmos criptográficos próprios.
- Não registrar credenciais em logs.
- Não registrar tokens de autenticação em logs.
- Não registrar conteúdo sensível desnecessariamente.

## 24.3. Armazenamento local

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

# 25. Observabilidade e diagnóstico

A aplicação deve fornecer ferramentas suficientes para diagnosticar
problemas multimídia e de comunicação em tempo real.

## 25.1. Tecnologias

| Tecnologia | Responsabilidade |
|---|---|
| tracing | Logs e eventos estruturados |
| tracing-subscriber | Configuração e consumo dos eventos |
| OpenTelemetry | Instrumentação opcional |
| Qt Logging Categories | Logs internos dos componentes Qt |
| QML Profiler | Profiling da interface |
| Instruments | Profiling no macOS |
| Windows Performance Analyzer | Profiling no Windows |
| perf | Profiling no Linux |

## 25.2. Métricas obrigatórias

### Captura

- Dispositivo ativo.
- Resolução negociada.
- FPS solicitado.
- FPS real.
- Formato de pixels.
- Taxa de captura.
- Falhas de captura.
- Tempo de inicialização.
- Tempo de recuperação de dispositivo.

### Processamento de vídeo

- Tempo de processamento por frame.
- Tempo de inferência ONNX.
- Tempo de processamento GPU.
- Conversões de formato.
- Quantidade de cópias de frames, quando instrumentável.
- Frames descartados.
- Ocupação das filas.
- Latência do pipeline.

### Encoding e decoding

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

### Áudio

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

### WebRTC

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

### Interface gráfica

- FPS da interface.
- Tempo de renderização.
- Tempo de resposta das interações.
- Quantidade de delegates ativos.
- Tempo de criação de componentes.
- Utilização de memória.
- Utilização de CPU.
- Utilização de GPU, quando mensurável.

## 25.3. Painel de diagnóstico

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

# 26. Metas de performance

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

## 26.1. Cenários de benchmark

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

Também comparar com a versão Tauri existente, utilizando:

- Mesmos dispositivos.
- Mesma resolução.
- Mesmo FPS.
- Mesmo codec, quando possível.
- Mesma quantidade de participantes.
- Mesmas condições de rede.
- Mesmos efeitos ativos.

Não declarar que Qt/QML é mais performático apenas por não utilizar
WebView.

A vantagem precisa ser demonstrada por medições reais.

---

# 27. Estrutura definitiva do projeto

```text
desktop-app/
├── Cargo.toml
├── Cargo.lock
├── CMakeLists.txt
├── CMakePresets.json
│
├── ui/
│   └── qml/
│       ├── application/
│       ├── components/
│       ├── layouts/
│       ├── screens/
│       ├── chat/
│       │   ├── messages/
│       │   ├── attachments/
│       │   ├── renderers/
│       │   ├── reactions/
│       │   └── composer/
│       │
│       ├── meetings/
│       │   ├── prejoin/
│       │   ├── participants/
│       │   ├── video-grid/
│       │   ├── controls/
│       │   ├── screen-sharing/
│       │   └── device-selection/
│       │
│       ├── calendar/
│       ├── settings/
│       ├── previewers/
│       ├── popovers/
│       ├── dialogs/
│       ├── notifications/
│       └── themes/
│
├── crates/
│   ├── app-core/
│   ├── app-state/
│   ├── qt-bridge/
│   ├── authentication/
│   ├── chat/
│   ├── calendar/
│   ├── storage/
│   ├── synchronization/
│   ├── notifications/
│   ├── signaling/
│   ├── meetings/
│   │
│   ├── media-capture/
│   │   ├── src/
│   │   │   ├── camera.rs
│   │   │   ├── microphone.rs
│   │   │   ├── screen.rs
│   │   │   ├── window.rs
│   │   │   └── devices.rs
│   │   └── Cargo.toml
│   │
│   ├── media-playback/
│   │   ├── src/
│   │   │   ├── audio.rs
│   │   │   ├── video.rs
│   │   │   └── mixer.rs
│   │   └── Cargo.toml
│   │
│   ├── media-codecs/
│   │   ├── src/
│   │   │   ├── video_encoder.rs
│   │   │   ├── video_decoder.rs
│   │   │   ├── opus_encoder.rs
│   │   │   ├── opus_decoder.rs
│   │   │   └── formats.rs
│   │   └── Cargo.toml
│   │
│   ├── media-effects/
│   │   ├── src/
│   │   │   ├── segmentation.rs
│   │   │   ├── background_blur.rs
│   │   │   ├── background_replacement.rs
│   │   │   ├── color_adjustment.rs
│   │   │   ├── composition.rs
│   │   │   └── gpu.rs
│   │   └── Cargo.toml
│   │
│   ├── audio-processing/
│   │   ├── src/
│   │   │   ├── processing.rs
│   │   │   ├── echo_reference.rs
│   │   │   ├── resampling.rs
│   │   │   ├── voice_activity.rs
│   │   │   └── audio_meter.rs
│   │   └── Cargo.toml
│   │
│   ├── media-orchestration/
│   │   ├── src/
│   │   │   ├── session.rs
│   │   │   ├── video_pipeline.rs
│   │   │   ├── audio_pipeline.rs
│   │   │   ├── screen_pipeline.rs
│   │   │   ├── synchronization.rs
│   │   │   ├── quality_controller.rs
│   │   │   └── recovery.rs
│   │   └── Cargo.toml
│   │
│   ├── rtc-client/
│   │   ├── src/
│   │   │   ├── peer_connection.rs
│   │   │   ├── tracks.rs
│   │   │   ├── transport.rs
│   │   │   ├── negotiation.rs
│   │   │   ├── statistics.rs
│   │   │   └── events.rs
│   │   └── Cargo.toml
│   │
│   └── diagnostics/
│
├── native/
│   ├── qt/
│   │   ├── capture/
│   │   ├── playback/
│   │   ├── models/
│   │   ├── bridge/
│   │   └── rendering/
│   │
│   └── platform/
│       ├── macos/
│       ├── windows/
│       └── linux/
│
├── assets/
│   ├── icons/
│   ├── fonts/
│   ├── backgrounds/
│   ├── shaders/
│   ├── models/
│   └── mock-media/
│
├── tests/
│   ├── unit/
│   ├── integration/
│   ├── end-to-end/
│   ├── interoperability/
│   ├── visual-regression/
│   ├── performance/
│   └── platform/
│
├── scripts/
│   ├── build/
│   ├── package/
│   └── diagnostics/
│
└── docs/
    ├── architecture/
    ├── media-pipelines/
    ├── platform-support/
    └── benchmarks/
```

Esta estrutura é uma referência arquitetural.

Não criar crates, diretórios ou abstrações desnecessárias apenas para
reproduzir literalmente essa organização.

Avaliar a estrutura atual do projeto antes de determinar a separação
definitiva dos módulos.

O objetivo é modularidade real, e não complexidade arquitetural
desnecessária.

---

# 28. Estratégia de migração da Native Media Engine

A Native Media Engine existente deve ser progressivamente substituída
pelas bibliotecas definidas nesta arquitetura.

Não excluir imediatamente seu código-fonte sem compreender todas as
funcionalidades já implementadas.

## 28.1. Auditoria obrigatória

Antes da migração:

- Analisar integralmente a Native Media Engine existente.
- Identificar todos os módulos.
- Identificar dependências.
- Identificar integrações específicas por sistema operacional.
- Identificar código de captura.
- Identificar código de reprodução.
- Identificar código de processamento.
- Identificar código de encoding.
- Identificar código de decoding.
- Identificar código de transporte.
- Identificar implementações de gerenciamento de dispositivos.
- Identificar implementações de recuperação de falhas.
- Identificar funcionalidades existentes e efetivamente funcionais.
- Identificar funcionalidades incompletas.
- Identificar funcionalidades experimentais.
- Identificar código que pode ser reaproveitado.
- Identificar código que deve ser descartado.

## 28.2. Matriz inicial de substituição

| Implementação anterior | Nova implementação | Estratégia |
|---|---|---|
| Enumeração de câmeras própria | QMediaDevices | Substituir |
| Enumeração de microfones própria | QMediaDevices | Substituir |
| Enumeração de alto-falantes própria | QMediaDevices | Substituir |
| Captura de câmera por plataforma | QCamera | Substituir quando validado |
| Captura de microfone por plataforma | QAudioSource | Substituir quando validado |
| Reprodução de áudio própria | QAudioSink | Substituir quando validado |
| Captura de monitor própria | QScreenCapture | Substituir quando validado |
| Captura de janela própria | QWindowCapture | Substituir quando validado |
| Renderização de vídeo própria | Qt Quick VideoOutput | Substituir |
| Players de mídia próprios | QMediaPlayer | Substituir |
| Encoding de vídeo próprio | FFmpeg | Substituir |
| Decoding de vídeo próprio | FFmpeg | Substituir |
| Codec Opus próprio | libopus | Substituir |
| Implementação WebRTC própria | rtc / webrtc-rs | Substituir |
| Cancelamento de eco próprio | WebRTC APM / Sonora | Substituir |
| Supressão de ruído própria | WebRTC APM / Sonora | Substituir |
| Segmentação própria | ONNX Runtime + modelo | Substituir ou integrar |
| Efeitos GPU existentes | wgpu | Reaproveitar se adequado |
| Captura de áudio do sistema | APIs específicas | Reaproveitar se necessário |
| Gerenciamento de sessões | Media Orchestration | Reaproveitar e simplificar |
| Sinalização Microsoft Teams | Signaling Adapter | Preservar e adaptar |
| Autenticação existente | Application Core | Preservar |
| Lógica de reuniões | Meeting Controller | Preservar e adaptar |

## 28.3. Fluxo de migração

```mermaid
flowchart TD
    OLD["Existing Native Media Engine"]

    OLD --> AUDIT["Complete Technical Audit"]

    AUDIT --> INVENTORY["Feature and Dependency Inventory"]

    INVENTORY --> CLASSIFY{"Classify Component"}

    CLASSIFY -->|Qt already provides| QT["Replace with Qt Multimedia"]

    CLASSIFY -->|RTC protocol| RTC["Replace with rtc"]

    CLASSIFY -->|Codec| CODECS["Replace with FFmpeg / libopus"]

    CLASSIFY -->|Audio processing| AUDIO["Replace with APM / Sonora"]

    CLASSIFY -->|GPU effects| GPU["Integrate ONNX / wgpu"]

    CLASSIFY -->|Platform-specific gap| NATIVE["Preserve Native Adapter"]

    CLASSIFY -->|Business logic| CORE["Preserve Rust Core"]

    QT --> VALIDATION["Functional Validation"]
    RTC --> VALIDATION
    CODECS --> VALIDATION
    AUDIO --> VALIDATION
    GPU --> VALIDATION
    NATIVE --> VALIDATION
    CORE --> VALIDATION

    VALIDATION --> BENCHMARK["Performance Benchmark"]

    BENCHMARK --> REMOVE["Remove Obsolete Implementation"]
```

## 28.4. Regra de remoção

Somente remover a implementação antiga de uma funcionalidade após:

1. A nova implementação estar funcional.
2. A integração estar concluída.
3. Os testes necessários terem sido executados.
4. O comportamento ter sido validado.
5. A performance ter sido medida.
6. As plataformas suportadas terem sido verificadas.
7. As dependências antigas terem sido identificadas.
8. Não existirem consumidores ativos da implementação anterior.

Não manter duas implementações permanentemente sem necessidade.

A arquitetura final deve possuir uma única implementação principal
para cada responsabilidade.

---

# 29. Estratégia de implementação por etapas

## Etapa 1 — Auditoria e preparação

- Analisar projeto Tauri existente.
- Analisar projeto Qt/QML existente.
- Analisar Native Media Engine existente.
- Mapear funcionalidades.
- Mapear dependências.
- Definir versão do Qt.
- Definir versão de rtc ou webrtc.
- Definir versão de CXX-Qt.
- Validar compatibilidade das dependências.
- Validar condições de licenciamento.
- Elaborar matriz de migração.
- Criar ambiente de build multiplataforma.

## Etapa 2 — Fundação Qt/Rust

- Integrar Qt Quick.
- Integrar QML.
- Integrar CXX-Qt.
- Expor application state.
- Expor models para QML.
- Integrar Qt Multimedia.
- Integrar Qt PDF.
- Integrar sistema de temas.
- Integrar tratamento de erros.
- Integrar logs estruturados.

## Etapa 3 — Dispositivos e captura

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

## Etapa 4 — Prova de interoperabilidade RTC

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

## Etapa 5 — Codecs

- Integrar FFmpeg.
- Integrar libopus.
- Implementar encoding de vídeo.
- Implementar decoding de vídeo.
- Implementar encoding de áudio.
- Implementar decoding de áudio.
- Implementar conversão de formatos.
- Implementar timestamps.
- Integrar codecs ao rtc.
- Validar hardware acceleration.
- Implementar fallback por software.

## Etapa 6 — Reuniões completas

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

## Etapa 7 — Processamento avançado de áudio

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

## Etapa 8 — Processamento avançado de vídeo

- Integrar ONNX Runtime.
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

## Etapa 9 — Otimizações

- Identificar gargalos por profiling.
- Otimizar conversões de formato.
- Otimizar buffers.
- Otimizar filas.
- Otimizar processamento GPU.
- Otimizar comunicação entre Rust e Qt.
- Otimizar renderização de múltiplos vídeos.
- Implementar zero-copy onde possível.
- Implementar controle adaptativo de qualidade.
- Reduzir consumo de CPU.
- Reduzir consumo de memória.

## Etapa 10 — Validação multiplataforma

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

## Etapa 11 — Remoção da engine anterior

- Confirmar paridade funcional.
- Confirmar ausência de consumidores da engine antiga.
- Remover implementações substituídas.
- Remover dependências obsoletas.
- Remover bridges obsoletas.
- Remover código morto.
- Atualizar documentação.
- Executar regressão completa.

---

# 30. Build e distribuição multiplataforma

## 30.1. Ferramentas

| Tecnologia | Responsabilidade |
|---|---|
| Cargo | Build e gerenciamento de dependências Rust |
| CMake | Build dos componentes Qt/C++ |
| Ninja | Executor de build |
| CXX-Qt | Integração de build Rust e Qt |
| Qt Deployment Tools | Distribuição de bibliotecas e plugins |
| CI/CD | Build e testes automatizados |

A estratégia de integração entre Cargo e CMake deve possuir um fluxo
de build reproduzível e documentado.

Não depender de configurações manuais específicas da máquina de um
desenvolvedor.

## 30.2. Dependências nativas

Gerenciar explicitamente:

- Qt.
- Plugins Qt Multimedia.
- Qt PDF.
- Qt SVG.
- FFmpeg.
- libopus.
- ONNX Runtime.
- Bibliotecas de processamento de áudio.
- Runtimes específicos de hardware.
- Bibliotecas auxiliares necessárias.

O FFmpeg utilizado pelo backend interno do Qt Multimedia não deve
ser tratado automaticamente como uma API pública disponível para o
core Rust.

A integração direta com FFmpeg pode exigir dependências próprias.

Investigar compatibilidade de versões, carregamento de bibliotecas
dinâmicas e possíveis conflitos entre distribuições do FFmpeg.

## 30.3. macOS

- Gerar application bundle `.app`.
- Distribuir frameworks Qt necessários.
- Distribuir bibliotecas nativas necessárias.
- Configurar Info.plist.
- Configurar permissões de câmera e microfone.
- Configurar entitlements aplicáveis.
- Configurar code signing.
- Configurar notarização.
- Validar Apple Silicon.
- Validar Intel, se suportado.
- Gerar DMG ou instalador quando necessário.

## 30.4. Windows

- Distribuir bibliotecas Qt.
- Distribuir plugins Qt necessários.
- Distribuir DLLs das dependências.
- Distribuir runtimes necessários.
- Configurar assinatura de código quando aplicável.
- Gerar instalador.
- Validar instalação em máquina limpa.
- Validar atualização da aplicação.
- Validar desinstalação.

## 30.5. Linux

Avaliar formatos de distribuição:

- AppImage.
- Flatpak.
- DEB.
- RPM.

Validar:

- Dependências de sistema.
- Compatibilidade de glibc.
- Plugins Qt.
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

# 31. Licenciamento

A arquitetura deve priorizar bibliotecas open-source e evitar
dependências comerciais desnecessárias.

Entretanto, open-source não significa ausência de obrigações legais
ou ausência de custos em qualquer cenário de distribuição.

| Tecnologia | Licenciamento geral a verificar |
|---|---|
| Qt | LGPL / GPL / Comercial, conforme módulo |
| Qt Multimedia | LGPL / GPL / Comercial |
| Qt PDF | LGPL / GPL / Comercial e licenças de terceiros |
| CXX-Qt | MIT / Apache-2.0 |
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

## 31.1. Pontos de atenção

- Verificar licença de cada módulo Qt utilizado.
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

# 32. Estratégia de testes

## 32.1. Testes unitários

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

## 32.2. Testes de integração

Validar:

- CXX-Qt e QML.
- Qt Multimedia e Rust.
- QVideoSink e processamento de vídeo.
- QAudioSource e processamento de áudio.
- QAudioSink e reprodução PCM.
- FFmpeg e rtc.
- libopus e rtc.
- ONNX Runtime e wgpu.
- wgpu e Qt Quick.
- Encoder e controle de bitrate.
- Decoder e renderização.
- Processamento de áudio e referência AEC.

## 32.3. Testes end-to-end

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

## 32.4. Testes de interoperabilidade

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

## 32.5. Testes visuais

Comparar a implementação Qt/QML com a implementação Tauri/React.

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

# 33. Bibliotecas e documentação de referência

## Qt

- Qt Framework:
  https://www.qt.io/

- Qt Quick:
  https://doc.qt.io/qt-6/qtquick-index.html

- Qt Multimedia:
  https://doc.qt.io/qt-6/qtmultimedia-index.html

- Qt Quick Controls:
  https://doc.qt.io/qt-6/qtquickcontrols-index.html

- Qt PDF:
  https://doc.qt.io/qt-6/qtpdf-index.html

- Qt Shader Tools:
  https://doc.qt.io/qt-6/qtshadertools-index.html

- QMediaDevices:
  https://doc.qt.io/qt-6/qmediadevices.html

- QCamera:
  https://doc.qt.io/qt-6/qcamera.html

- QAudioSource:
  https://doc.qt.io/qt-6/qaudiosource.html

- QAudioSink:
  https://doc.qt.io/qt-6/qaudiosink.html

- QVideoSink:
  https://doc.qt.io/qt-6/qvideosink.html

- QVideoFrame:
  https://doc.qt.io/qt-6/qvideoframe.html

- QScreenCapture:
  https://doc.qt.io/qt-6/qscreencapture.html

- QWindowCapture:
  https://doc.qt.io/qt-6/qwindowcapture.html

## Rust e integração

- Rust:
  https://www.rust-lang.org/

- Tokio:
  https://tokio.rs/

- CXX-Qt:
  https://github.com/KDAB/cxx-qt

- CXX:
  https://github.com/dtolnay/cxx

## WebRTC

- rtc:
  https://github.com/webrtc-rs/rtc

- webrtc:
  https://github.com/webrtc-rs/webrtc

- WebRTC:
  https://webrtc.org/

- WebRTC Audio Processing:
  https://webrtc.googlesource.com/src/+/refs/heads/main/modules/audio_processing/

## Processamento de áudio

- Sonora:
  https://github.com/dignifiedquire/sonora

- Opus:
  https://opus-codec.org/

- RNNoise, alternativa especializada:
  https://github.com/xiph/rnnoise

## Processamento de vídeo

- FFmpeg:
  https://ffmpeg.org/

- ffmpeg-next:
  https://crates.io/crates/ffmpeg-next

- libyuv:
  https://chromium.googlesource.com/libyuv/libyuv/

## GPU e inteligência artificial

- wgpu:
  https://github.com/gfx-rs/wgpu

- ONNX Runtime:
  https://onnxruntime.ai/

- ort:
  https://github.com/pykeio/ort

## Observabilidade

- tracing:
  https://github.com/tokio-rs/tracing

- OpenTelemetry Rust:
  https://github.com/open-telemetry/opentelemetry-rust

---

# 34. Stack final consolidada

| Categoria | Tecnologia principal |
|---|---|
| Framework desktop | Qt 6 |
| Interface gráfica | Qt Quick |
| Linguagem da interface | QML |
| Componentes interativos | Qt Quick Controls |
| Layouts | Qt Quick Layouts |
| Renderização gráfica | Qt Quick Scene Graph |
| Abstração gráfica | Qt RHI |
| Ícones vetoriais | Qt SVG |
| Preview PDF | Qt PDF Quick |
| Imagens e GIFs | Qt Quick Image / AnimatedImage |
| Captura multimídia | Qt Multimedia |
| Gerenciamento de dispositivos | QMediaDevices |
| Captura de câmera | QCamera |
| Captura de microfone | QAudioSource |
| Reprodução de áudio | QAudioSink |
| Captura de tela | QScreenCapture |
| Captura de janela | QWindowCapture |
| Renderização de vídeo | QVideoSink / VideoOutput |
| Integração Rust/Qt | CXX-Qt |
| Core da aplicação | Rust |
| Runtime assíncrono | Tokio |
| Comunicação HTTP | Reqwest |
| Comunicação WebSocket | Tokio Tungstenite |
| Persistência local | SQLite / SQLx ou solução existente |
| Comunicação WebRTC | rtc / webrtc-rs |
| Encoding e decoding de vídeo | FFmpeg |
| Bindings Rust para FFmpeg | ffmpeg-next |
| Encoding e decoding de áudio | libopus |
| Conversão de formatos | FFmpeg / libyuv |
| Resampling de áudio | FFmpeg libswresample |
| Cancelamento de eco | WebRTC APM / Sonora |
| Supressão de ruído | WebRTC APM / Sonora |
| Controle automático de ganho | WebRTC APM / Sonora |
| Inferência de modelos | ONNX Runtime |
| Bindings Rust para ONNX | ort |
| Segmentação de pessoas | Modelo ONNX especializado |
| Processamento de vídeo GPU | wgpu |
| Desfoque de fundo | ONNX Runtime + wgpu |
| Substituição de fundo | ONNX Runtime + wgpu |
| Shaders de interface | Qt Shader Tools |
| Logs | tracing |
| Instrumentação | OpenTelemetry, quando necessário |
| Build Rust | Cargo |
| Build nativo | CMake / Ninja |
| Integrações específicas | APIs nativas apenas quando necessárias |

---

# 35. Diagrama definitivo da arquitetura

```mermaid
flowchart TD
    subgraph PRESENTATION["Presentation Layer"]
        QML["QML Components"]
        QUICK["Qt Quick"]
        CONTROLS["Qt Quick Controls"]
        PDF["Qt PDF"]
        SCENE["Qt Quick Scene Graph"]

        QML --> QUICK
        CONTROLS --> QUICK
        PDF --> QUICK
        QUICK --> SCENE
    end

    subgraph BRIDGE["Native Integration"]
        CXXQT["CXX-Qt"]
        QOBJECT["Qt Objects / Signals / Models"]
        NATIVE["Minimal C++ Adapters"]

        CXXQT <--> QOBJECT
        CXXQT <--> NATIVE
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

    subgraph CAPTURE["Qt Multimedia Capture"]
        CAMERA["QCamera"]
        MIC["QAudioSource"]
        SCREEN["QScreenCapture"]
        WINDOW["QWindowCapture"]
        DEVICES["QMediaDevices"]
    end

    ORCHESTRATION <--> CAPTURE

    subgraph VIDEO["Video Processing"]
        ONNX["ONNX Runtime / ort"]
        WGPU["wgpu"]
        YUV["Format Conversion"]
        VIDEO_CODEC["FFmpeg Video Codec"]

        ONNX --> WGPU
        WGPU --> YUV
        YUV --> VIDEO_CODEC
    end

    subgraph AUDIO["Audio Processing"]
        RESAMPLE["Resampling"]
        APM["WebRTC APM / Sonora"]
        OPUS["libopus"]

        RESAMPLE --> APM
        APM --> OPUS
    end

    CAMERA --> VIDEO
    SCREEN --> VIDEO
    WINDOW --> VIDEO

    MIC --> AUDIO

    subgraph RTC["WebRTC Protocol Stack"]
        WEBRTC["rtc / webrtc-rs"]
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

    subgraph PLAYBACK["Qt Multimedia Playback"]
        VIDEO_SINK["QVideoSink"]
        VIDEO_OUTPUT["VideoOutput"]
        AUDIO_SINK["QAudioSink"]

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

# 36. Fluxo completo de uma reunião

```mermaid
sequenceDiagram
    participant UI as Qt Quick UI
    participant MC as Meeting Controller
    participant QT as Qt Multimedia
    participant SIG as Signaling Adapter
    participant RTC as rtc
    participant PROC as Processing Pipeline
    participant CODEC as FFmpeg / Opus
    participant SERVER as Remote Services

    UI->>MC: Join meeting

    MC->>QT: Validate devices and permissions

    QT-->>MC: Device availability

    MC->>SIG: Initialize meeting session

    SIG->>SERVER: Authenticate and negotiate meeting

    SERVER-->>SIG: Session information

    SIG-->>MC: Meeting configuration

    MC->>RTC: Initialize peer connection

    RTC->>SERVER: Negotiate media transport

    SERVER-->>RTC: Connection established

    MC->>QT: Start selected capture devices

    QT->>PROC: Raw video frames and PCM

    PROC->>CODEC: Processed media

    CODEC->>RTC: Encoded media

    RTC->>SERVER: Send media

    SERVER->>RTC: Receive remote media

    RTC->>CODEC: Encoded remote frames

    CODEC->>QT: Decoded media

    QT->>UI: Render video and playback audio

    UI->>MC: Leave meeting

    MC->>QT: Stop capture and playback

    MC->>RTC: Close connection

    MC->>SIG: Leave remote session

    MC->>PROC: Release processing resources

    MC-->>UI: Meeting ended
```

Este diagrama é conceitual.

A ordem exata da autenticação, negociação e inicialização deve respeitar
o protocolo remoto e as APIs selecionadas.

---

# 37. Critérios obrigatórios de aceite

## 37.1. Arquitetura

- [ ] Não utilizar WebView.
- [ ] Não utilizar Chromium.
- [ ] Não utilizar Electron.
- [ ] Não utilizar Tauri no novo aplicativo.
- [ ] Não utilizar Qt WebEngine.
- [ ] Utilizar Rust como core.
- [ ] Utilizar QML como interface declarativa.
- [ ] Utilizar Qt Quick como engine gráfica.
- [ ] Utilizar Qt Multimedia como infraestrutura de captura.
- [ ] Utilizar bibliotecas especializadas para processamento.
- [ ] Eliminar a Native Media Engine antiga após validação.
- [ ] Não criar uma nova engine monolítica com outro nome.
- [ ] Manter separação clara de responsabilidades.

## 37.2. Dispositivos

- [ ] Enumerar câmeras.
- [ ] Enumerar microfones.
- [ ] Enumerar alto-falantes.
- [ ] Detectar hotplug.
- [ ] Detectar remoção de dispositivos.
- [ ] Permitir troca de dispositivos.
- [ ] Recuperar dispositivos desconectados.
- [ ] Tratar permissões.
- [ ] Encerrar corretamente capturas.

## 37.3. Vídeo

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

## 37.4. Áudio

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

## 37.5. Compartilhamento de tela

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

## 37.6. Efeitos

- [ ] Integrar ONNX Runtime.
- [ ] Integrar modelo de segmentação.
- [ ] Integrar wgpu.
- [ ] Implementar desfoque de fundo.
- [ ] Implementar substituição de fundo.
- [ ] Implementar composição de frames.
- [ ] Garantir equivalência entre preview e transmissão.
- [ ] Medir impacto de performance.
- [ ] Implementar fallback quando necessário.

## 37.7. WebRTC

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

## 37.8. Performance

- [ ] Não bloquear a thread de UI.
- [ ] Não trafegar mídia pelo JavaScript do QML.
- [ ] Não serializar frames em JSON.
- [ ] Não converter frames em Base64.
- [ ] Implementar backpressure.
- [ ] Implementar buffer pools quando apropriado.
- [ ] Evitar cópias desnecessárias.
- [ ] Evitar conversões desnecessárias.
- [ ] Validar estabilidade de reuniões longas.
- [ ] Comparar performance com Tauri.
- [ ] Documentar resultados dos benchmarks.

## 37.9. Multiplataforma

- [ ] Validar macOS.
- [ ] Validar Windows.
- [ ] Validar Linux.
- [ ] Validar Linux X11.
- [ ] Validar Linux Wayland.
- [ ] Validar empacotamento.
- [ ] Validar instalação em ambiente limpo.
- [ ] Documentar limitações específicas por plataforma.

---

# 38. Matriz final de responsabilidades

| Responsabilidade | Implementar do zero? | Solução |
|---|---|---|
| Engine gráfica | Não | Qt Quick |
| Layouts | Não | QML / Qt Quick Layouts |
| Controles interativos | Não | Qt Quick Controls |
| Renderização de PDF | Não | Qt PDF |
| Renderização de imagens | Não | Qt Quick |
| Reprodução de GIFs | Não | AnimatedImage |
| Captura de câmera | Não | Qt Multimedia |
| Captura de microfone | Não | Qt Multimedia |
| Reprodução de áudio | Não | Qt Multimedia |
| Captura de monitor | Não, quando Qt atender | Qt Multimedia |
| Captura de janela | Não, quando Qt atender | Qt Multimedia |
| Captura de áudio do sistema | Parcialmente | APIs nativas |
| Enumeração de dispositivos | Não | QMediaDevices |
| Renderização de vídeo | Não | QVideoSink / VideoOutput |
| Protocolo WebRTC | Não | rtc |
| Protocolos criptográficos | Não | rtc |
| Codecs de vídeo | Não | FFmpeg |
| Codec Opus | Não | libopus |
| Cancelamento de eco | Não | WebRTC APM / Sonora |
| Supressão de ruído | Não | WebRTC APM / Sonora |
| Controle automático de ganho | Não | WebRTC APM / Sonora |
| Inferência neural | Não | ONNX Runtime |
| Modelo de segmentação | Preferencialmente não | Modelo existente |
| Efeitos de vídeo | Integração e shaders | wgpu |
| Sinalização do Teams | Integração específica | Implementação existente |
| Gerenciamento de reuniões | Sim | Rust |
| Gerenciamento de estado | Sim | Rust |
| Orquestração multimídia | Sim | Rust |
| Sincronização audiovisual | Integração | RTC + timestamps + buffers |
| Controle adaptativo de qualidade | Integração | RTC + codecs |
| Recuperação de dispositivos | Integração | Qt + Rust |
| Interface gráfica específica do produto | Sim | QML |

---

# 39. Riscos técnicos e limitações conhecidas

| Risco | Impacto | Estratégia |
|---|---|---|
| Compatibilidade com Microsoft Teams | Alto | Prova de interoperabilidade antecipada |
| Limitações de captura em Wayland | Alto | Validar PipeWire e XDG Desktop Portal |
| Captura de áudio do sistema | Médio/Alto | Adapters específicos por plataforma |
| Maturidade de rtc | Médio/Alto | Validar versão e funcionalidades |
| Jitter buffering incompleto | Alto | Avaliar componente especializado |
| Interoperabilidade Qt e wgpu | Alto | Implementar e medir integração |
| Zero-copy multiplataforma | Alto | Otimização progressiva |
| Compatibilidade de codecs | Alto | Testes reais de negociação |
| Hardware acceleration | Médio/Alto | Fallback por software |
| Cancelamento de eco | Alto | Validar referência e alinhamento temporal |
| Distribuição de dependências nativas | Médio/Alto | Build e testes automatizados |
| Licenciamento | Alto | Auditoria de dependências e configuração |
| Regressões durante migração | Alto | Substituição incremental |
| Consumo de memória em reuniões grandes | Alto | Profiling e gerenciamento de recursos |

## 39.1. Decisões ainda dependentes de investigação

- Utilizar rtc diretamente ou a camada assíncrona webrtc.
- Utilizar WebRTC APM tradicional ou Sonora.
- Selecionar modelo de segmentação de pessoas.
- Selecionar execution providers do ONNX Runtime.
- Definir configuração de build do FFmpeg.
- Definir codecs prioritários.
- Definir versões exatas das bibliotecas.
- Definir estratégias de interoperabilidade GPU.
- Definir estratégia de jitter buffering.
- Definir suporte efetivo a simulcast.
- Definir integrações específicas para compartilhamento de áudio.
- Definir mecanismos compatíveis com o Microsoft Teams.

Não considerar essas decisões definitivamente validadas apenas porque
as bibliotecas possuem APIs relacionadas às funcionalidades desejadas.

A implementação atual da Native Media Engine deve ser analisada antes
da remoção definitiva de seus componentes.

---

# 40. Diretrizes finais e inegociáveis

## Não reinventar a roda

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
  quando o Qt Multimedia atender aos requisitos.

## Não reconstruir a Native Media Engine com outro nome

A Media Orchestration Layer deve ser uma camada de integração.

Não deve transformar-se em uma nova engine multimídia monolítica.

Cada biblioteca especializada deve assumir sua responsabilidade.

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

## Não introduzir WebView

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

## Não comprometer a fidelidade visual

A versão Qt/QML deve manter a fidelidade visual e funcional da versão
Tauri/React.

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

## Não declarar sucesso sem evidências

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

# 41. Resumo executivo da arquitetura definitiva

A aplicação será construída com:

- Qt 6.
- Qt Quick.
- QML.
- Qt Quick Controls.
- Qt Multimedia.
- Qt PDF.
- CXX-Qt.
- Rust.
- Tokio.
- rtc / webrtc-rs.
- FFmpeg.
- libopus.
- ONNX Runtime.
- wgpu.
- WebRTC APM ou Sonora.

## Arquitetura simplificada

```mermaid
flowchart TD
    UI["Qt Quick / QML"]

    UI <--> BRIDGE["CXX-Qt"]

    BRIDGE <--> CORE["Rust Core + Tokio"]

    CORE <--> ORCHESTRATION["Media Orchestration"]

    ORCHESTRATION <--> QT["Qt Multimedia"]

    QT --> CAPTURE["Camera / Microphone / Screen / Window"]

    ORCHESTRATION <--> VIDEO["ONNX Runtime + wgpu"]

    ORCHESTRATION <--> AUDIO["WebRTC APM / Sonora"]

    VIDEO <--> CODECS["FFmpeg"]
    AUDIO <--> OPUS["libopus"]

    CODECS <--> RTC["rtc / webrtc-rs"]
    OPUS <--> RTC

    RTC <--> SERVER["Remote Media Infrastructure"]

    QT --> OUTPUT["Native Audio / Video Playback"]

    OUTPUT --> UI
```

## Resultado esperado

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
- Com interface visualmente fiel à versão Tauri.
- Com gerenciamento eficiente de dispositivos.
- Com mecanismos de reconexão.
- Com infraestrutura de observabilidade.
- Com suporte a múltiplos participantes.

A Native Media Engine própria deixa de existir como infraestrutura
multimídia monolítica.

Em seu lugar, haverá uma arquitetura baseada na integração de
bibliotecas especializadas, com Rust responsável pela orquestração
e Qt responsável pela interface, captura e reprodução multimídia.

O objetivo não é escrever a maior quantidade possível de código
nativo.

O objetivo é escrever a menor quantidade necessária de código próprio,
sem comprometer funcionalidade, estabilidade, qualidade, performance
ou capacidade de manutenção.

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
