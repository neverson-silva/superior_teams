# `media-engine-lab`

Host standalone para inspecionar a engine e executar os fluxos locais que já existem. Usa a API por Application Services do crate `media-engine`; permanece fora do app Tauri e não usa WebView para capturar ou processar mídia.

Exceções diretas ao adapter devem se restringir à fronteira nativa do host — como criar a janela/surface, dirigir picker no event loop, medir adapter em benchmark ou inspecionar métricas e recursos específicos do SDK — e devem continuar documentadas em `docs/media-engine/ARCHITECTURE.md`.

Consulte a [matriz de testes e execução](../../../docs/media-engine/TEST_MATRIX.md) antes de iniciar fluxos com câmera, áudio, tela, permissões ou hardware.
