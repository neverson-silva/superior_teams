# Captura de câmeras Linux: YU12, negociação e FPS

## Causa e correção

A Iriun Webcam deste host (`/dev/video2`, 1280×720) anuncia somente `YU12`.
O adaptador raw e o seletor realtime aceitavam apenas NV12, P010, YUYV e GREY;
por isso a câmera falhava antes de chegar ao preview ou aos efeitos.

A captura agora reconhece 22 formatos comuns. A conversão preserva resolução,
ordem espacial dos pixels, timestamps, colorimetria e metadados de orientação.
Os layouts seguem os contratos do kernel para [YUV planar](https://docs.kernel.org/userspace-api/media/v4l/pixfmt-yuv-planar.html),
[YUV packed](https://docs.kernel.org/userspace-api/media/v4l/pixfmt-packed-yuv.html) e
[RGB](https://docs.kernel.org/userspace-api/media/v4l/pixfmt-rgb.html).

| Entrada V4L2 | Frame entregue |
| --- | --- |
| NV12, P010, YUYV, GREY | Layout nativo e leases existentes |
| YU12, YV12, NV21 | NV12 em armazenamento CPU próprio |
| UYVY, YVYU, VYUY | YUYV em armazenamento CPU próprio |
| RGB3, BGR3, AR24, XR24, AB24, XB24, RA24, RX24, BA24, BX24, BGR4, RGB4 | BGRA em armazenamento CPU próprio |

A normalização respeita stride/padding de cada linha, ordem U/V e ordem dos
bytes RGB. Valores X/padding não viram alpha zero. O frame convertido é
imutável e independente do buffer reciclado pelo driver; clones continuam
legíveis depois de parar a captura. Essa cópia aparece em
`owned_cpu_copy_bytes`; este caminho não é zero-copy. A infraestrutura de
inferência/composição pode usar aceleradores independentemente dessa cópia.

`LinuxV4l2Capture::mode()` preserva o FourCC negociado com a câmera e
`format()` descreve o layout normalizado entregue aos consumidores. O helper
`linux_v4l2_video_format()` continua descrevendo layouts nativos diretos; não
deve ser usado para interpretar bytes YU12 como se já estivessem em NV12.

O seletor realtime compartilha a lista do adaptador, tenta até quatro modos
MJPEG e oito modos raw, e ainda tenta o modo atual quando a enumeração não
informa intervalos discretos. Se a captura nativa falhar, o decoder V4L2 do
FFmpeg instalado pode negociar outro formato e entregar BGRA. A inicialização
desse fallback exige receber o primeiro frame em até cinco segundos. Filas
continuam limitadas e a saída mantém dimensões explícitas. Falhas dos caminhos
nativo e FFmpeg são reportadas em conjunto.

Havia também uma inversão na chamada realtime: para 30 FPS ela passava
`frame_rate_numerator=1, frame_rate_denominator=30`. Esses campos são FPS,
enquanto o ioctl V4L2 usa o inverso, segundos por frame. A chamada agora passa
30/1; a conversão para o ioctl já era responsabilidade do adaptador.

## Validação executada neste host em 20/12/2026

| Verificação | Resultado |
| --- | --- |
| Contratos de frames, formatos e V4L2 | 40 testes aprovados |
| Paridade com FFmpeg sobre fixtures geradas | 15 conversões com bytes idênticos em um teste aprovado |
| Iriun: captura nativa YU12 → NV12 | 83 frames recebidos, zero rejeitados, fila de capacidade 1; 46 frames antigos descartados enquanto o consumidor debug convertia para preview |
| Iriun: frames retidos após stop e clone | Pixels inalterados; stop idempotente; armazenamento próprio confirmado |
| Iriun: contrato realtime usado pelo desktop | 32 previews em 3.066 ms, 1280×720; antes da correção da fração, 3 em 3.028 ms |
| Iriun: decoder de compatibilidade forçado | 54 frames BGRA em 3.006 ms; stop idempotente |
| Webcam integrada `/dev/video0`: contrato realtime | 57 previews em 3.142 ms, 1280×720 |

Os ensaios usaram build debug e coincidiram com compilação do aplicativo;
esses números não são um benchmark nem comprovam preview a 30 FPS. Nenhum
vídeo foi transmitido a uma reunião. A validação exercitou o mesmo contrato
de captura/preview consumido pelo desktop, sem automatizar a janela GPUI.
Os demais formatos foram exercitados com fixtures; isto não certifica todas
as câmeras, codecs, drivers, layouts multi-planar ou plataformas. As adições
de packing desta correção se aplicam à captura single-planar.

Comandos a partir da raiz:

```sh
cargo test --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-engine-tests --test linux_v4l2_camera_formats --test linux_v4l2_capture --test video_frame_contracts --locked
cargo test --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-engine-tests --test linux_v4l2_camera_formats packing_conversions_match_ffmpeg_reference --locked -- --ignored --nocapture
SUPERIORTEAMS_V4L2_TEST_DEVICE=/dev/video2 cargo test --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-engine-tests --test linux_v4l2_camera_formats live_ --locked -- --ignored --test-threads=1 --nocapture
SUPERIORTEAMS_V4L2_TEST_DEVICE=/dev/video0 cargo test --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-engine-tests --test linux_v4l2_camera_formats live_camera_delivers_preview_through_the_desktop_capture_contract --locked -- --ignored --nocapture
```

Os testes de câmera e de FFmpeg são opt-in. Os ensaios não gravam imagens
reais no repositório. Frame dumps e métricas de blur/GPU não são produzidos
por essa suíte.

`cargo check` do adaptador e do desktop passou. O rustfmt dos arquivos desta
correção e `git diff --check` passaram. O `cargo fmt --check` do desktop
encontrou uma diferença preexistente em
`src/infrastructure/local/desktop_notifications/linux.rs:39`. O Clippy
estrito do adaptador encontrou cinco problemas preexistentes em
`adapters/linux_call_audio.rs`, no acesso a planos de
`adapters/linux_video.rs` e em `linux/audio_playback.rs`; esses trechos não
foram alterados para esta tarefa. Nenhum arquivo de `vendor/` foi alterado.
