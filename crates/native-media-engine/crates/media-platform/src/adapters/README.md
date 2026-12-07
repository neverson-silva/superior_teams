# Adapters nativos e outbound ports

`adapters/{macos,linux,windows}.rs` conecta os ports de `media-application` às implementações nativas existentes em `media-platform/src/{macos,linux,windows}.rs` e seus submódulos. Os arquivos de adapter implementam contratos; eles não substituem nem duplicam o backend nativo.

Use `cfg(target_os)` para compilar somente o adapter e SDK do alvo em build. Uma mudança específica de plataforma deve ficar nesse adapter, no código nativo correspondente, dependências condicionais, testes do SO e documentação relacionada. Não altere outro backend para acomodar o adapter atual.

Mantenha as particularidades de cada API, ownership, thread/apartment affinity, surfaces, buffers, clocks e tratamento de erro. Os contratos não devem provocar cópias, readbacks, boxing ou dispatch dinâmico no hot path. Frames nativos continuam atravessando a fronteira por recursos opacos retidos.

Quando uma chamada de baixo nível pertencer ao event loop/UI do host, a integração do picker, superfície ou drawable pode permanecer na borda e deve estar justificada em `docs/media-engine/ARCHITECTURE.md`. Testes de adapter também podem usar a API nativa diretamente quando essa é a unidade sob teste.
