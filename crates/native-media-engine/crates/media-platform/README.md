# `media-platform`

Backends nativos e probes por sistema operacional. `src/adapters/{macos,linux,windows}.rs` implementa os outbound ports de `media-application` sobre os módulos nativos mantidos em `src/{macos,linux,windows}.rs` e seus submódulos.

SDKs e bindings ficam em dependências `cfg(target_os)`. O build inclui o adapter do target selecionado; isso não prova que a API ou o hardware foram iniciados. `collect_host_report` separa capabilities anunciadas, sondadas e ativas. A política Linux pura fica em `linux_model.rs`, fora de `media-core` e sem I/O.

Preserve ownership, afinidade de thread/apartment, surfaces, buffers, timestamps, sincronização GPU, cleanup e tratamento de erro nativo. Use os READMEs em `src/adapters/` e `docs/media-engine/ARCHITECTURE.md` para as fronteiras e exceções justificadas.

No Linux, a captura V4L2 aceita 22 formatos raw comuns. `YU12`/`YV12`/`NV21`, variantes de YUV 4:2:2 e RGB são normalizados para NV12, YUYV ou BGRA em frames CPU imutáveis; os formatos nativos existentes preservam seus leases. `LinuxV4l2Capture::mode()` descreve o dispositivo e `format()` descreve os frames entregues. O contrato realtime tenta outros modos compatíveis e pode usar o FFmpeg instalado para negociar/decodificar outros formatos, validando a chegada do primeiro frame. Disponibilidade do decoder não garante suporte a todo codec ou driver. Veja a [correção e validação de câmeras Linux](../../linux-camera-formats.md).
