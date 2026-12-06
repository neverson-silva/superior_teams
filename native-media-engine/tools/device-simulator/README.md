# device-simulator (macOS)

CLI macOS para inventário de mídia e testes de hot-plug com resultado confirmado por APIs do sistema. O código fica junto à Native Media Engine; o binário instalado é uma cópia compilada por usuário, em `~/Library/Application Support/SuperiorTeams/device-simulator/`, e o comando é publicado em `/opt/homebrew/bin/device-simulator`.

## Instalar

Dependências usadas neste Mac:

- Xcode Command Line Tools (`swiftc`), já fornecidos pelo ambiente de desenvolvimento.
- BetterDisplay 5.3.3 para desconexão lógica de monitor pelo recurso de gerenciamento de conexão.
- `uhubctl` 2.6.0 para descobrir hubs USB com chaveamento de energia por porta. O teste atual não encontrou hub compatível.

```sh
native-media-engine/tools/device-simulator/install.sh
device-simulator doctor
device-simulator list monitors
device-simulator list cameras
device-simulator status --json
```

Instalação das duas dependências no host que serviu de referência:

```sh
brew install uhubctl
brew install --cask --appdir="$HOME/Applications" betterdisplay
```

BetterDisplay precisa estar aberto e sua integração de linha de comando habilitada. Algumas configurações de conexão física exigem BetterDisplay Pro; a disponibilidade é verificada pela execução e pela confirmação do sistema, não presumida.

## Operações

```sh
device-simulator disconnect monitor <id|uuid|nome>
device-simulator reconnect monitor <id|uuid|nome>
device-simulator cycle monitor <id|uuid|nome> --count 3 --offline 2 --online 3
device-simulator scenario run monitor-hotplug --id <uuid> --count 3 --offline 2 --online 3
device-simulator watch monitors
device-simulator watch cameras
device-simulator watch audio
device-simulator restore
```

O monitor é removido da topologia lógica do macOS por BetterDisplay. O CLI valida a remoção/retorno consultando CoreGraphics e exige uma tela interna online antes e depois de cada operação. Ele persiste o UUID/estado do monitor antes de desconectá-lo, tenta restaurar em falha e oferece `restore` após encerramento inesperado. A configuração de resolução/layout é registrada na evidência do comando; o CLI pede ao macOS/BetterDisplay que reaplique o layout lembrado, sem escrever modos ou mover a tela principal manualmente.

Esse teste lógico não desliga o painel, não corta o cabo de vídeo nem substitui a validação física de perda de sinal/Thunderbolt. Os dois métodos devem ser registrados com nomes diferentes nos resultados.

## Limites confirmados neste Mac

Diagnóstico realizado em macOS 27.2.1, arm64, MacBook Pro Mac16,1 / Apple M4:

- CoreGraphics vê a tela interna (ID 1) e uma tela externa `S22A33x` (ID 3, 1920×1080). `S22A33x` é o EDID anunciado pelo monitor atualmente conectado; o Dell U3425WE não estava na topologia observada nesta sessão.
- AVFoundation enumera C920 (`0x112000046d082d`), câmera integrada e Iriun virtual.
- `uhubctl 2.6.0` retorna `No compatible devices detected`. O caminho USB mostra a C920 sob hubs GenesysLogic, mas isso não comprova chaveamento por porta. A CLI recusa `-f` e não chama `sudo uhubctl` para nenhum hub desconhecido.
- macOS não oferece um método público genérico para fazer uma câmera reaparecer como removida sem cortar seu barramento USB. `AVCaptureSession.stopRunning()` ou fechar o stream só simula parada do consumidor, não desconexão. O CLI não rotula isso como hot-plug.
- `disconnect/reconnect camera` lista a indisponibilidade exata; só executaria corte de energia quando um hub compatível e o mapeamento inequívoco do dispositivo à porta forem confirmados. Neste Mac, nenhuma alteração de câmera é executada.
- Áudio (`list microphones`, `list speakers`) ainda mostra o inventário agregado do `system_profiler`; não faz seleção de endpoint, troca de padrão ou remoção. Alterar device default e remover um endpoint também são operações diferentes.
- `watch` compara snapshots consultados no macOS a cada segundo. Cada registro diz que é mudança observada pelo inventário; não implica que a ferramenta emitiu um comando. Em JSON, cada mudança é uma linha JSON (NDJSON) sem banner inicial. A enumeração de câmera é feita via AVFoundation; esta versão não assina `AVCaptureDeviceWasConnectedNotification`/`AVCaptureDeviceWasDisconnectedNotification`.
- Cenários de monitor são executáveis e confirmados. Cenários de câmera, áudio, simultâneo, aleatório e stress ainda não foram implementados; a CLI retorna erro em vez de simular sucesso.

## Segurança e recuperação

- A tela interna nunca pode ser alvo, mesmo em `--dry-run`.
- Operações de monitor só são permitidas se o ID resolve a um único display externo e a tela interna está online.
- A identidade persistente usada para monitor é o UUID do BetterDisplay; nomes/IDs ambíguos falham.
- `--dry-run` não toca no sistema. `--json` emite eventos estruturados com estado anterior, esperado, observado, método, resultado, timestamp e duração.
- Um erro de reconexão mantém o arquivo `restore-state.json`. Depois de recuperar a tela externa, rode `device-simulator restore` e confira `device-simulator list monitors`.
- A ferramenta não muda SIP, não instala extensões, não muda permissões TCC, não força hubs sem capacidade anunciada, não desliga o display interno e não altera armazenamento.

## Evidência desta validação

`doctor` e `list` foram comparados com `system_profiler`, AVFoundation, CoreGraphics, BetterDisplay e `uhubctl`. Um ciclo real de desconexão lógica do monitor externo `S22A33x` passou: CoreGraphics deixou de enumerar o UUID em ~0,9 s; BetterDisplay reconectou o mesmo UUID e CoreGraphics voltou a enumerá-lo em ~1,1 s. A tela interna permaneceu online. A câmera não foi desligada, pois o sistema não anunciou hub compatível. Para repetir o monitor com uma pausa de dois segundos:

```sh
device-simulator cycle monitor FF990A3E-F5ED-4A27-9D87-F2F6C6EB8B5A --count 1 --offline 2 --online 2 --json
```

Em 2026-12-04, smoke tests passaram; o comando instalado foi usado para desconectar e restaurar o monitor, executar ciclos acompanhados por `watch monitors --json` e interromper um ciclo com SIGINT. O observador reportou snapshots com 1 monitor (interno) e depois 2 (interno + externo); os ciclos registrados mais recentes completaram em 0,83–0,94 s para remover e 0,97–0,995 s para retornar. `device-simulator restore` e a recuperação após SIGINT trouxeram o monitor de volta e limparam o estado persistido. O relatório JSON versionado em `evidence/2026-12-04/hotplug-validation.json` registra a configuração e os limites desta validação.

Na repetição em 04/12 à noite (timestamp UTC 05/12 02:31), `doctor`, inventários, `status` e `tests/device-simulator-smoke.sh` passaram. Um ciclo lógico adicional no mesmo externo de 1920×1080 teve confirmação CoreGraphics em 908 ms (offline) e 1007 ms (online); a tela interna permaneceu online e `savedRestoreState` terminou `null`. O inventário USB foi conferido por IORegistry: a C920 aparece em `locationID=0x112000`, sob dois hubs GenesysLogic; `uhubctl` ainda não reconheceu uma porta individualmente comutável e `system_profiler SPUSBDataType` veio vazio. Nenhum ciclo de câmera ou mudança de áudio foi executado. Os dados completos e a distinção entre remoção lógica e física estão no JSON da evidência.

### Compatibilidade observada

| Dispositivo | Método | Desconexão real | Desconexão lógica | Reconexão | Evento verificado | Estado |
|---|---|---:|---:|---:|---|---|
| Tela externa `S22A33x` (1920×1080) | BetterDisplay + CoreGraphics | Não | Sim | Sim | Inventário CoreGraphics passou de 2 para 1 e voltou para 2 telas | Validado nesta sessão |
| Tela interna `Color LCD` | Proteção do CLI | Não | Não permitida | Não aplicável | Permaneceu online durante os ciclos | Protegida |
| Logitech C920 USB | AVFoundation enumera; `uhubctl` procura chaveamento por porta | Não neste hub | Não implementada | Não | Operação retornou código 3 sem ação | Bloqueada pelo hardware observado |
| Câmera integrada / Iriun | AVFoundation | Não | Não implementada | Não | Enumeradas no inventário | Inventário apenas |
| Microfones e saídas | `system_profiler` | Não | Não implementada | Não implementada | Inventário agregado | Inventário apenas |

O monitor Dell U3425WE descrito no pedido não estava conectado/visível nesta sessão; o externo encontrado foi `S22A33x`. A simulação BetterDisplay é lógica (remove o monitor da topologia apresentada ao sistema) e não prova remoção física do cabo ou perda real de sinal.

Sem permissões especiais, inventário e hot-plug lógico de monitor funcionam como usuário. O corte físico USB requer um hub externo que anuncie e implemente chaveamento individual; pode exigir privilégio administrativo e só deve ser executado depois de confirmar que a porta não alimenta armazenamento, rede, teclado ou o próprio monitor.
