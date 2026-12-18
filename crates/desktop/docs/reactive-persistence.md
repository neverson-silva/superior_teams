# Persistência local

O banco armazena estado local; a aplicação continua responsável por coordenar
sync, realtime, projeções e atualizações da UI. RocksDB não publica eventos de
domínio nem substitui a sincronização com o Teams.

```text
Graph / realtime / ações da UI
               │
               ▼
 Application services e MessageEngine
               │ contratos Superior Teams
               ▼
     infrastructure::local::database
               │
               ▼
          RocksDatabase
               │
               ▼
     superior-local-persistence
               │
               ▼
             RocksDB
```

## Responsabilidades

- `database_adapter.rs` preserva a fronteira de persistência que os serviços
  usam. Os tipos de domínio não importam APIs RocksDB.
- `rocks_database.rs` implementa os métodos do adapter: codificação das
  entidades, chaves, índices secundários e operações atômicas.
- `crates/local-persistence` é o engine adapter independente da aplicação.
  Ele controla a abertura do diretório, namespaces com prefixos de chave, snapshots,
  codificação versionada e gravações.
- Realtime atualiza o banco através dos serviços da aplicação. A mesma operação
  publica a atualização correspondente no GPUI; nenhuma consulta periódica ao
  banco tenta simular subscriptions.

## Leituras e gravações

Leituras usam snapshots RocksDB curtos. O adapter não carrega o banco inteiro em
memória. O trabalho bloqueante é executado por `spawn_blocking`, fora da thread
de renderização.

Gravações passam por um único actor FIFO por banco de conta, com fila limitada a
8 comandos e microbatches de até 4. Cada comando aplica mudanças em um
overlay; uma falha de staging aborta o overlay. O commit grava um `WriteBatch`
atômico e usa `sync=true`. Erros de commit não são reaplicados, pois o resultado
de persistência pode ser incerto; closures de storage precisam ser replay-safe
quando o actor isola uma operação que falhou durante o staging.

Transações têm limites de 100.000 mutações e 32 MiB de bytes staged. Operações
potencialmente grandes de conversas, mensagens, presença e páginas são divididas
em lotes. Páginas grandes de mensagens usam um manifest oculto: os itens e
corpos são gravados em lotes, e a página fica visível junto com o cursor somente
na transação final. Stages abandonados são limpos ao abrir a conta.

O pequeno `watch` de revisão local é o mecanismo que já existia no adapter
LMDB. Ele acorda a projeção direcionada de unread e da conversa selecionada;
paginação também usa a revisão para reconciliar o estado visível. Não é change
stream do RocksDB e não observa tabelas ou linhas.

## Diretórios de armazenamento

Cada conta usa um diretório `account-<hash>.rocksdb`. Outros arquivos locais de
armazenamento não participam da abertura dessa conta; o app não os consulta nem
tenta importar seu conteúdo. O RocksDB começa com seu próprio armazenamento e
as rotinas normais do app o preenchem durante o uso e a sincronização.

## Recursos do engine

- Block cache compartilhado de 16 MiB.
- Memtable budget compartilhado de 8 MiB e write buffer de 4 MiB.
- Um job de background e até 64 arquivos abertos.
- Sem compressão configurada.
- WAL padrão do RocksDB e `sync=true` nos commits do actor.

Os valores são limites explícitos iniciais do adapter; latência, throughput,
RSS e uso de disco ainda precisam de medições comparativas representativas para
serem tratados como calibrados.
