# `media-core`

Domain e políticas compartilhadas da Native Media Engine. Contém formatos/metadata, recursos opacos de frame, filas limitadas, métricas de transferência, lifecycle, evidência de capability, configuração de codec e seleção de backend.

O crate não depende de APIs de SO, SDK de mídia, Tauri, WebView ou adapters. Regras que só fazem sentido para Linux ficam em `media-platform/src/linux_model.rs`, mesmo quando podem ser testadas por fixtures no Mac. Não mova I/O ou handles nativos para o core e não reduza requisitos específicos de plataforma para forçar uma abstração comum.

Os contratos compartilhados são testados em `crates/native-media-engine/tests/common/`; testes Linux do modelo puro permanecem em `tests/linux/` e não provam runtime Linux.
