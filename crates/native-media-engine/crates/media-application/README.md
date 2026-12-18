# `media-application`

Application layer da Native Media Engine. Agrupa operações existentes em services coesos e declara os outbound ports que eles consomem.

## Services existentes

- `DeviceService`: enumeração de dispositivos/fontes por requests tipados.
- `PermissionService`: pedidos explícitos de consentimento; não é chamado por inventários passivos.
- `DiagnosticsService`: relatório de capabilities e seleção baseada na política de domínio.
- `AudioService`: captura de microfone, captura de áudio do sistema, reprodução e o diagnóstico de tom já existente.
- `CameraService`: inicia captura e devolve `ManagedMediaSession` com tipos de frame nativos.
- `VideoService`: source de vídeo existente, abertura de GPU/codecs, importação, processamento, composição e apresentação.
- `ScreenSharingService`: captura, snapshot Portal e polling do picker do sistema.
- `ManagedMediaSession`: wrapper stateful que coordena lifecycle e cleanup da sessão nativa.

## Organização

`src/services/` contém a orquestração de aplicação. `src/ports/` contém os contratos outbound, pequenos e agrupados por capacidade. A API inbound é publicada pelo crate `media-engine`; não se cria um trait para cada service por formalidade.

Use Application Services, não Use Case per Operation. Não adicione uma struct/arquivo com `execute()` para cada método. Agrupe novas operações apenas quando comportamento funcional existente justificar o service; não crie placeholders para Meetings/RTC ou Hardening.

Services recebem adapters no construtor. Métodos expõem operações semanticamente nomeadas. Recursos ativos com ownership ou afinidade nativa — sessão de captura, importer, processor ou picker do sistema — podem permanecer como parâmetros/valores de execução. Não copie frames para atravessar ports: use tipos associados e preserve as superfícies nativas.

Testes ficam no package externo `crates/native-media-engine/tests/`: composição e services em `common/application_services.rs`, contratos compartilhados em `common/` e integrações de adapters sob cada plataforma.
