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
