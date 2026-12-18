# Perfil de desempenho do SuperiorTeams

Este documento separa números observados de capacidades expostas pelo WebView. O orçamento do cache de mensagens não representa a memória total do app: RSS do Tauri, WebView, cache do SQLite, imagens decodificadas e GPU ficam fora dele.

## Medições disponíveis no app

No chat, abra o painel com `⌘+Shift+P` no macOS ou `Ctrl+Shift+P` nos demais sistemas. Ele mede FPS de apresentação do WebView em janelas de 1 segundo, p95 do intervalo entre frames, proporção de intervalos acima de 20 ms e estatísticas do cache Rust. O painel também registra runtime/plataforma identificados pelo WebView, suporte a WebGL/WebGPU, renderer quando divulgado, heap JS quando o runtime expõe essa API e disponibilidade de câmera/WebRTC.

O painel só mede FPS enquanto está aberto; a própria sobreposição adiciona trabalho mínimo à tela. FPS da UI não é FPS de vídeo. Heap JS não é RSS. WebGL disponível e o nome do renderer não provam que o compositor nativo está acelerado por hardware.

## Carga inicial de mensagens

Depois de restaurar a sessão e proteger o cache da conta, o splash consulta uma página limitada da lista, sincroniza a conversa selecionada anteriormente e até três conversas recentes adicionais. Cada sincronização solicita no máximo a janela mais recente de 50 mensagens; o Rust persiste as respostas em SQLite e não devolve corpos de mensagens ao splash. O chat lê seus IDs e apenas a janela visível depois que a interface abre. O restante do catálogo continua no sincronizador em segundo plano, e páginas antigas do histórico são carregadas sob demanda. A tela de abertura tem um limite de 12 segundos e cai para o cache local se a rede não concluir a etapa; isso não significa que todo o histórico remoto foi sincronizado. Esses limites descrevem o comportamento implementado, não uma medição de duração ou RAM.

## Captura de memória do processo

Com `npx tauri dev` já em execução, rode o coletor sem empacotar o aplicativo:

```sh
node scripts/profile-tauri.mjs --seconds=60 --interval-ms=1000 --label=idle
```

O padrão grava JSONL em `artifacts/performance/`. O coletor registra RSS/working set e CPU do processo Tauri e dos descendentes identificáveis. Pode-se apontar um processo explicitamente com `--pid=PID`. Em macOS, processos XPC do WebKit são iniciados pelo `launchd`, então não aparecem como descendentes: só passe `--webview-pids=PID,...` quando Instruments confirmar que pertencem a esta janela. A soma de RSS pode contar páginas compartilhadas mais de uma vez.

Para comparar builds/sistemas, use o mesmo hardware, resolução, quantidade de conversas e sequência: abrir o app, aguardar 60 s sem interação, percorrer uma conversa longa do início ao fim, abrir 100 conversas diferentes e retornar à primeira. Faça uma captura separada por etapa, com a app aquecida, sem DevTools e sem outras cargas variáveis. Registre o FPS no painel no mesmo trecho de rolagem. Compare mediana e p95, não uma amostra isolada.

## WebView e vídeo por plataforma

| Sistema | Runtime esperado | Memória e processos | Compositor/GPU e vídeo |
| --- | --- | --- | --- |
| macOS | WKWebView (WebKit) | Instruments Activity Monitor / Allocations; atribua XPC à janela antes de somar | Instruments Core Animation/Metal; valide decode/encode com WebRTC stats e Instruments |
| Windows | WebView2 (Chromium) | coletor inclui descendentes; confirme working set do `msedgewebview2.exe` pela árvore do app/ETW | Windows Performance Recorder/Analyzer e GPUView; valide hardware decode/encode e frame drops |
| Linux | WebKitGTK | coletor inclui descendentes (`WebKitWebProcess` e `WebKitNetworkProcess`) | `perf`/Mutter ou compositor da sessão; valide VA-API/codec no sistema e frames WebRTC |

O app ainda não implementa chamadas de vídeo. Portanto não há medição de qualidade de chamada ou comparação de codec nesta etapa. `VideoCallPerformanceSampler` está pronto para coletar, durante uma chamada futura, resolução/FPS da câmera, FPS e frames descartados/codificados/decodificados, tempo de encode/decode, bitrate, perda, jitter, RTT e razão de limitação de qualidade via `RTCPeerConnection.getStats()`. Os campos ausentes variam por WebView/codec e devem permanecer `null`, não ser inferidos.

## Evidência local desta implementação

- Captura de 8 s do Tauri dev no macOS: RSS combinado mediano de **429,4 MiB** (mín. 380,8; p95 430,5; máx. 430,5), CPU média 0,65%. Incluí o processo Tauri e os três XPC WebKit recém-criados junto da janela durante a captura. Como XPC não é filho do app e o macOS pode reutilizar workers entre janelas, a atribuição desses workers é provável, mas ainda precisa ser confirmada no Instruments. RSS combinado não desconta páginas compartilhadas e não deve ser lido como memória física exclusiva.
- Nesse intervalo, o processo Tauri sozinho ficou em aproximadamente **121 MiB RSS**; o processo WebContent variou de aproximadamente **223 a 268 MiB**. A captura está em [`2026-11-19T00-35-32.147Z-dev-idle-macos.jsonl`](../artifacts/performance/2026-11-19T00-35-32.147Z-dev-idle-macos.jsonl). Foi uma leitura curta de desenvolvimento/idle, sem sequência de rolagem ou benchmark antes/depois; portanto não demonstra melhoria nem representa uso estabilizado.
- Captura posterior de 60,4 s do processo Tauri no `npx tauri dev`, macOS 27.2.1 (build 26B131), hardware `Mac16,1` com 24 GiB de memória: 58 amostras, RSS mediano de **95,6 MiB** (mín. 93,4; p95 95,6; máx. 95,7) e CPU média de 0,78%. O artefato [`2026-11-19T09-50-19.210Z-goal-continuation-idle.jsonl`](../artifacts/performance/2026-11-19T09-50-19.210Z-goal-continuation-idle.jsonl) inclui somente o PID Tauri (`56943`); workers XPC WebKit ficaram fora, então esses valores não representam a memória total do app e não são comparáveis à captura anterior. Nenhum dado de compositor/GPU foi coletado.
- Windows e Linux não foram executados neste ambiente. Os nomes de runtime e comandos indicados acima são o alvo esperado; precisam ser confirmados nas respectivas máquinas.
- Não se declara ganho de FPS/RAM antes de executar o protocolo idêntico antes/depois e guardar os artefatos JSONL e o relatório do painel.
