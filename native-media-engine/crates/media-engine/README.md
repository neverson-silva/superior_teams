# `media-engine`

Inbound API e composition root da Native Media Engine.

`MediaEngine::for_host()` monta os adapters compilados para o target atual. `MediaEngine::with_adapters(adapter)` permite a composição explícita em testes/hosts. O root constrói os Application Services com as dependências injetadas e publica getters coesos:

```rust
let engine = MediaEngine::for_host();
engine.audio();
engine.camera();
engine.video();
engine.screen_sharing();
engine.devices();
engine.permissions();
engine.diagnostics();
```

Não coloque a orquestração de cada operação no root, não use service locator e não adicione um use case por método. Os services estão em `media-application`; os contratos de domínio em `media-core`; a composição depende de `media-platform` para selecionar o adapter nativo. Não altere o escopo funcional da engine ao reorganizar a API.

No Linux, `devices().discover_devices(CameraAccess)` faz inventário passivo dos nós V4L2 de captura e preserva falhas de acesso. `devices().discover_devices(MicrophoneAccess)` lista fontes `Audio/Source` do registry PipeWire sem abrir stream. O pedido de acesso à câmera usa o XDG Camera Portal e retorna `LinuxCameraPermissionRequest`; chame `cancel()` ou descarte o handle para cancelar o worker e fechar uma interação Portal pendente. O handle D-Bus usa token aleatório do sistema e falha fechado se não conseguir gerá-lo, conforme a [interface Request do Portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Request.html); se um Portal antigo devolver outro caminho, o adapter reassina a resposta nesse handle e limpa o caminho correto. Após consentimento, `LinuxPortalCameraCaptureRequest` consome o remote PipeWire restrito retornado pelo Portal. A política de acesso ao microfone é aplicada quando o stream PipeWire é iniciado.

`capture_pipewire_video` permite uma reconexão depois que um stream `Video/Source` ativo é interrompido, limitada a uma tentativa e a um alvo estável por nome; `recovery_attempts` registra a tentativa. Falha antes do primeiro frame, ausência de frames, IDs numéricos potencialmente reutilizáveis e remotes restritos pelo Camera Portal não fazem retry automático.

`LinuxCameraCaptureRequest.mode` pode solicitar resolução, FOURCC raw e FPS para captura V4L2. A sessão informa o resultado real em `LinuxV4l2Capture::mode()`, e cada frame preserva colorimetria retornada pelo driver, domínio monotônico quando marcado por V4L2 e transformação quando rotação/espelhamento são expostos pelos controles do dispositivo. O formato e o intervalo anteriores são restaurados depois que os buffers MMAP e todas as leases de frame forem liberados; `stop()` retorna `ModeRestorePending` se um consumidor ainda retiver um frame e permite aguardar novamente após liberar a lease.
