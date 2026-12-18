# Profiling de desempenho (somente desenvolvimento)

Este guia reúne o diagnóstico local do app GPUI. Com `dev-profiling`, eventos
`tracing`, traces de ciclo de vida, spans e amostras de processo são gravados em
JSON Lines, sem exigir serviço externo. A coleta só compila em perfis com
assertions de debug e só é incluída quando a feature é pedida. Um build debug
normal e qualquer build release permanecem sem essa instrumentação.
`dev-profiling-full` também ativa captura de alocações e tarefas Tokio, com
overhead maior.

Execute os comandos a partir da raiz do repositório.

## Captura integrada

Captura local com eventos e spans JSONL, amostras do processo, fases de
inicialização, instrumentação da UI, trace GPU e operações já instrumentadas de
rede e banco:

```sh
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling
```

O arquivo JSONL é criado automaticamente na pasta temporária do sistema, com
nome `superior-teams-profile-<pid>-<timestamp>.jsonl`. Para escolher outro
caminho, defina `SUPERIOR_TEAMS_PROFILE_LOG=/caminho/diagnostico.jsonl`. Os
arquivos rodam ao atingir 32 MiB e mantêm até cinco partes anteriores. A coleta
começa automaticamente quando o binário foi compilado com `dev-profiling`;
`SUPERIOR_TEAMS_PROFILING=0` a desativa. A amostragem do processo ocorre a cada
250 ms por padrão. `SUPERIOR_TEAMS_PROFILE_INTERVAL_MS` aceita de 100 a 10.000 ms.
Cada span gera eventos de criação, entrada, saída e fechamento para mostrar
frequência, hierarquia e tempo ocupado/ocioso. Isso aumenta o volume e o custo da
execução; os arquivos são rotacionados para manter esse diagnóstico limitado.

O JSONL inclui eventos de ciclo de vida sem conteúdo de mensagens, tokens ou
URLs. Ele cobre restauração de sessão, primeiro login, bootstrap local,
avatares, renderização inicial, catálogo, HTTP, sincronização, presença,
atividade, realtime, dispatch e scopes de UI já instrumentados. O formatter JSON
registra criação/entrada/saída/fechamento dos spans, inclusive duração ocupada e
ociosa quando o subscriber fornece essas medidas. Não captura cada linha de
código nem conteúdo de payloads. A métrica `cpu_pct` pode passar de 100% quando
o processo usa mais de um núcleo; `cpu_machine_pct` normaliza o uso pela
quantidade de CPUs lógicas para facilitar comparações entre máquinas.

### Captura forense pesada

Use este modo quando quiser alocações e estado das tarefas Tokio junto com a
instrumentação normal. A mudança de `RUSTFLAGS` recompila as dependências Tokio;
alocação e console adicionam overhead e alteram os tempos medidos.

```sh
RUSTFLAGS="--cfg tokio_unstable" \
SUPERIOR_TEAMS_PROFILE_INTERVAL_MS=250 \
SUPERIOR_TEAMS_TOKIO_CONSOLE=1 \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling-full
```

Abra o JSONL local, conecte `tokio-console` em `127.0.0.1:6669` se precisar
inspecionar tarefas em tempo real, e abra o trace GPU no Perfetto. Essa captura
combina instrumentos de alto overhead; use
`dev-profiling` em uma segunda execução para comparar consumo sem allocator e
Tokio Console.

Por padrão, o trace GPU é atualizado em `target/superior-teams-profiling/gpu-trace.json`, relativo ao diretório de trabalho do app. Para escolher outro caminho:

```sh
SUPERIOR_TEAMS_GPU_TRACE_PATH=/tmp/superior-teams-gpu-trace.json \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling
```

Abra o JSON no Perfetto ou em um visualizador compatível com Chrome Trace. O arquivo mantém por padrão as últimas 18.000 amostras de frame, escreve snapshots em segundo plano e descarta uma amostra se a fila de escrita estiver cheia. Ajuste o limite com `SUPERIOR_TEAMS_GPU_TRACE_MAX_FRAMES`.

## Onde os dados ficam

- **Eventos e spans:** o app grava JSON Lines automaticamente na pasta
  temporária. Use `SUPERIOR_TEAMS_PROFILE_LOG` para definir o caminho do arquivo.
  O arquivo é rotacionado em 32 MiB e mantém cinco partes antigas.
- **GPU:** o app atualiza automaticamente
  `target/superior-teams-profiling/gpu-trace.json`, relativo ao diretório de
  onde o app foi iniciado. É um snapshot circular das últimas 18.000 frames,
  regravado a cada dois segundos quando há amostras GPU. Se o adapter não
  suportar timestamp queries, pode não haver amostras nem arquivo.
- **Processo e startup:** amostras de CPU/RAM e eventos do ciclo de vida ficam
  no mesmo JSONL, com `run_id`, tempo monotônico, target, thread e contexto de
  spans.

Para guardar a sessão em um caminho conhecido:

```sh
SUPERIOR_TEAMS_PROFILE_LOG=/tmp/superior-teams-profile.jsonl \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling
```

O JSONL inclui spans por operação RocksDB, além dos spans de aplicação. Use
`time.busy` e `time.idle` no evento de fechamento para separar trabalho ativo da
espera pelo worker e pelo banco.

## Sequência de captura recomendada

1. Inicie a captura antes de abrir a janela de login.
2. Faça login e aguarde a lista local e a conversa selecionada aparecerem.
3. Aguarde a sincronização inicial de catálogo, mensagens, atividade e presença.
4. Deixe o app ocioso por cinco minutos para medir heartbeat, polling, sockets e presença em estabilidade.
5. Receba mensagens e alterações de presença enquanto a captura continua.
6. Pare a captura e compare intervalos de startup, carga inicial e idle.

Faça primeiro uma captura integrada. Repita com alocações ou Tokio Console separadamente, pois esses instrumentos adicionam overhead.

## O que cada instrumento mede

| Instrumento | Dados | Limites |
| --- | --- | --- |
| JSONL + `tracing` | Eventos e ciclo de vida dos spans instrumentados, com hierarquia, thread, duração, UI, operações RocksDB, HTTP, realtime e renders | Arquivo local rotacionado. Pilhas nativas e custo interno do SO exigem profiler do sistema. |
| `sysinfo` | CPU do processo, RSS, memória virtual, threads quando disponíveis e memória usada/total do host, por intervalo configurável | É uma amostra agregada, não uma atribuição de CPU por função. Threads podem aparecer como `unavailable` no macOS. Use Instruments para pilhas nativas. |
| Startup trace | Fases com tempo monotônico, geração da sessão, tentativas HTTP e amostras de memória | Gravado automaticamente no JSONL no build de diagnóstico; não captura payloads nem cada linha de código. |
| Tracy allocator | Eventos de alocação/liberação do alocador global, com pilhas até 16 frames | Ativado por `dev-profiling-allocations` ou `dev-profiling-full`; overhead alto e maior volume. |
| Tokio Console | Tarefas Tokio, períodos de espera, recursos e wakers | Requer build com `tokio_unstable`; use apenas em diagnóstico. |
| `wgpu-profiler` | Tempo GPU do passe principal de renderização do GPUI | Só mede esse passe. Não mede vídeo, efeitos de mídia, compositor do macOS nem todo o trabalho Metal do processo. Requer suporte a `TIMESTAMP_QUERY` no adapter. |
| Instruments (Apple) | CPU e pilhas nativas, heap/VM, threads e atividade Metal do processo inteiro | Use Time Profiler, Allocations, VM Tracker e Metal System Trace conforme disponíveis. Complementa os spans e o passe GPUI. |

## Renderização da UI e persistência local

Os spans `ui_scope` registram o tempo síncrono gasto nos renders e nos handlers
instrumentados. O campo `scope` identifica a view ou operação. A instrumentação
cobre os pontos de entrada `render` do crate e caminhos selecionados de
atualização/dispatch; renders e linhas podem gerar muitos eventos durante
invalidações. Compare duração e frequência antes de atribuir custo a um
componente.

Esses spans medem a execução Rust que constrói os elementos. No renderer
patchado, `draw`, `render_frame`, preparo de texturas, uploads e rotinas de texto
também emitem spans CPU no mesmo JSONL. Nenhum desses spans mede layout interno
do GPUI, pintura do compositor ou tempo de GPU. Para GPU, use o trace
`wgpu-profiler`; para CPU nativa e compositor, complemente com Instruments ou o
profiler do sistema operacional.

Os pontos de entrada do adapter RocksDB e seus helpers de leitura/escrita emitem
spans com o nome da operação. O tempo da chamada inclui a espera pelo worker e o
trabalho do banco; os eventos de fechamento separam o tempo ocupado (`time.busy`)
do tempo aguardando (`time.idle`). Isso localiza qual operação foi lenta sem
gravar argumentos ou conteúdo. Ainda não divide uma operação em iterator,
serialização e commit, nem registra bytes lidos/escritos. O change stream do app
não faz parte desse banco.

## Capturas opcionais

### Alocações

```sh
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling-allocations
```

Essa feature instala `tracy_client::ProfiledAllocator<System>` como alocador global e registra alocações com pilhas. Ela exige o visualizador Tracy e tem overhead elevado; use só quando o JSONL apontar crescimento de memória.

### Tokio Console

```sh
RUSTFLAGS="--cfg tokio_unstable" \
SUPERIOR_TEAMS_TOKIO_CONSOLE=1 \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --features dev-profiling-tokio
```

Conecte `tokio-console` a `127.0.0.1:6669`. O build precisa ser recompilado com esse `RUSTFLAGS`; esse modo não deve ser usado para comparar resultados de produção.

### GPU e a versão temporária do wgpu

`wgpu-profiler 0.28` precisa da linha `wgpu 30`. A feature `dev-profiling` seleciona `wgpu 30` apenas dentro do renderer GPUI patchado e instrumenta o passe principal com timestamp queries. O build normal continua usando `wgpu 31` no renderer. Outras dependências do app, como `native-media-effects`, continuam na versão de `wgpu` que declaram; portanto, o build de profiling pode conter as duas versões ao mesmo tempo.

Não foi feito downgrade global do workspace. Isso evita forçar a API antiga sobre os demais consumidores de `wgpu`. Se o adapter não expuser `TIMESTAMP_QUERY`, o app continua executando e registra que o profiler GPU foi desabilitado. O renderer não espera bloqueando a GPU para obter resultados.

## Segurança e comportamento

- Sem `dev-profiling`, não há Tracy, sampler de processo, allocator instrumentado nem `wgpu-profiler` no caminho padrão.
- Com a feature em perfil de desenvolvimento, a coleta começa automaticamente;
  `SUPERIOR_TEAMS_PROFILING=0` a desativa.
- Tracy está configurado para conexões locais, sob demanda, sem broadcast e sem transferência de código.
- Os spans de operações usam `skip_all`; não capture tokens, conteúdo de mensagens ou identificadores pessoais em novos campos.
- A instrumentação de GPU é opcional e limitada a quatro frames pendentes no renderer.
- Builds release não aceitam a feature `dev-profiling`; o profiler fica restrito
  a builds de desenvolvimento com a feature explícita.
