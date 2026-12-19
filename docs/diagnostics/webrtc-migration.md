# Migração do transporte WebRTC

## Matriz de decisão antes da implementação

A revisão inicial de `crates/desktop/Cargo.lock` resolve `webrtc` e `rtc` 0.21.3. O único consumidor direto do núcleo é o desktop. O histórico dos manifests nas refs locais contém os commits iniciais 42fdd1a4 e 54566e13. O código ativo em `meeting_rtc::RtcPeer` já cria uma conexão assíncrona por perna de reunião. O driver WebRTC já possui socket de mídia, timers e estado do protocolo. O alvo é a versão publicada 0.21.4.

| Responsabilidade e caminho atual | Classe | Decisão e validação |
|---|---|---|
| Socket de mídia, ICE, DTLS, SRTP, timers, SCTP e transceivers em `meeting_rtc::RtcPeer` | API pública WebRTC | Manter um driver Tokio por peer, configurar relay, codecs, tracks e feedback com as APIs expostas. Verificar negociação e fechamento local. |
| Seleção de interface em `meeting_call/signaling.rs` e descoberta de relay | Integração Teams | Manter seleção de interface e tratar 300 Try Alternate isoladamente se o cliente TURN upstream não o tratar. O driver controla a alocação autenticada e a mídia. Revalidar em Teams real. |
| SDP Teams, MID/MSID/SSRC/RID, assinaturas e roster em `meeting_sdp` e `meeting_call` | Integração Teams | Preservar tradução e mapeamento, exercitar fixtures SDP e chamada real. |
| Eventos de tracks e canais em `meeting_rtc` | Adaptação WebRTC | Consumir API assíncrona e vincular workers à vida do peer. Verificar encerramento e filas. |
| Publicação de Opus/H.264 e extensões MID/RID em `OutboundTrack` | Adaptação WebRTC | Manter TrackLocalStaticSample para uma packetização, com relógio da captura e extensões negociadas. Expor tipos de configuração pela API `webrtc`, sem dependência nem import do app a `rtc`. Verificar timestamps e interop em loopback. |
| Jitter limitado, NACK/RTX e reconstrução de H.264 | Adaptação WebRTC | Manter interceptors oficiais para feedback negociado. Manter a política local de prazo e depacketizer onde o upstream não oferece semântica equivalente. Testar reordenação, expiração e recuperação. |
| PLI/FIR por danos e espera de IDR | Adaptação WebRTC | Preservar decisão da aplicação, enviar por TrackRemote e tipos RTCP oficiais. Testar feedback em loopback e recuperação local. |
| Sondas de RTP/RTCP e dump de SDP | Redundante | Retirar interceptor de diagnóstico e dumps de linhas, manter estatísticas e eventos agregados. |
| Captura, reprodução, efeitos, encoder e decoder em Native Media Engine/Effects | Mídia nativa | Preservar contratos e backends. Rodar contratos no host e registrar limites para outros ambientes. |
| Seleção de camada, tela e sinalização de bitrate | Integração Teams e mídia nativa | Preservar regras e rotas existentes. Feedback de transporte não substitui a seleção de fonte do Teams nem o controle do encoder. |
| GPUI, fila de frames decodificados e composição | Aplicação | Preservar fluxo de publicação e métricas. Validar câmera e tela reais para qualidade visual. |

A baseline registrada na [análise de recepção](video-latency-2026-12-18.md) cobre 153 janelas, tipicamente 30 FPS, residência no jitter p50 de 99,8 ms e seleção de cena p50 de 22,7 ms. Uma espera p95 de 1,708 s na fila da chamada coincidiu com expiração da imagem. A sessão tem zero vídeo de saída. Comparação de câmera enviada exige uma nova baseline compatível.

## Implementação

O desktop fixa `webrtc` 0.21.4 com `runtime-tokio` e o provedor existente
`crypto-ring`. O driver continua responsável pelo protocolo e pelo socket
de mídia. A fila de callbacks de conexão, tracks e canais foi separada da
fila de mídia. A entrega de callbacks agora é imediata, com erro explícito
se a fila de controle saturar. O loop da chamada pode aguardar comandos
do driver sem manter o driver preso à fila de mídia. As tarefas de leitura
de tracks e canais pertencem à conexão e são canceladas no fechamento.

A remoção do interceptor de sonda elimina duas filas intermediárias e
o processamento de dumps de pacotes. Os logs de SDP usam resumos de
atributos em vez de linhas completas. O profiling continua usando as
métricas existentes de filas, jitter, decode, seleção da cena e recursos
do processo. A seleção da cena termina antes da apresentação física.

Na implementação inicial, `meeting_rtc/webrtc_types.rs` importava tipos do
crate `rtc`, pois o WebRTC.rs 0.21.4 os usa em assinaturas públicas sem
reexportá-los. O requisito do usuário é que o desktop não declare nem importe
o núcleo. A revisão de 2026-12-19 aplica um patch local pequeno ao WebRTC.rs:
reexporta os tipos de codec, feedback, codificação e extensão pela API
`webrtc::peer_connection`. O desktop remove a dependência direta `rtc`, importa
os tipos apenas de `webrtc` e elimina o módulo intermediário. O patch não
altera o driver, estado de protocolo, sockets, timers ou mídia. No grafo Cargo,
`rtc` continua como dependência interna do pacote `webrtc`.

A descoberta do relay em `meeting_rtc/teams_turn.rs` usa os componentes
STUN/TURN sem credenciais no probe. A versão 0.21.4 não segue o erro
300 Try Alternate no caminho do cliente TURN. O probe preserva a validação
do desafio e do endereço de redirecionamento. A alocação autenticada
continua no driver.

O jitter usa a estrutura de reordenação oficial, dentro da cadeia do
driver. O prazo local de 80 ms e a expiração de unidades de acesso em
300 ms foram mantidos. O interceptor completo padrão de jitter ancora
playout no timestamp RTP e não possui essa expiração por unidade. A montagem
Annex-B permanece no depacketizer antes do decoder nativo. Na saída,
`TrackLocalStaticSample` já packetiza audio e vídeo e preserva as extensões
Teams na mesma escrita. `TrackLocalStaticRTP` exigiria fornecer pacotes
já montados e duplicaria a responsabilidade atual.

## Feedback e controle de mídia

| Mecanismo | Responsável e limite verificado no código |
|---|---|
| SR/RR, NACK | Registro padrão do WebRTC. O gerador e o responder dependem de negociação. |
| RTX | O endpoint restaura RTX negociado após a cadeia de interceptores. O jitter local trabalha na cadeia, antes dessa restauração. O intervalo padrão de NACK é 100 ms, superior ao alvo de 80 ms antes de considerar RTT. Não há comprovação de recuperação efetiva por RTX na rota Teams. |
| PLI/FIR | A aplicação decide quando referências H.264 precisam de recuperação e envia via `TrackRemote::write_rtcp` conforme o feedback negociado. |
| TWCC | O registro padrão fornece o receptor de feedback de transporte e suas extensões. Isso não instala automaticamente pacing nem controle do encoder local. |
| REMB, bitrate e camada | Os limites do encoder e a seleção de fonte/camada continuam nas rotas de sinalização Teams. Anunciar feedback ou RID no SDP não demonstra adaptação automática nem SVC ativo. |
| Reconexão | A aplicação projeta o estado de conexão do WebRTC. A migração não introduz um fluxo de renegociação ICE restart com o Teams. |

Aplicação e desenvolvimento usam o mesmo transporte em macOS, Windows e
Linux. Captura, efeitos, encoders, decoders e apresentação continuam nas
camadas existentes. O loopback local valida transporte e feedback com
pacotes sintéticos. Qualidade visual, áudio de dispositivos, efeitos,
lobby, chamadas 1:1, compartilhamento e a rota de relay autenticada
exigem validação em sessões reais.

## Revalidação em 2026-12-19

O checkout recebido já continha a implementação descrita acima, incluindo a
fixação em 0.21.4, os testes de integração e o fechamento no Drop. Essas
alterações preexistentes foram preservadas. Nesta revisão foi acrescentada
prioridade determinística para overflow, eventos de controle e conclusão de
workers antes de consumir mídia em `RtcPeer::next_event`. Isso evita que uma
fila de mídia continuamente pronta retarde a observação de falhas. A mutação
do evento para profiling fica restrita à configuração DEV. Um teste de
regressão usa o driver real, sem oferta ou gathering, com controle e mídia
simultaneamente prontos.

A consulta oficial a https://docs.rs/webrtc/latest/webrtc/ retornou 0.21.4.
O fonte publicado confirma que tipos de codec usados em assinaturas assíncronas
não eram reexportados. O patch local em `crates/desktop/patches/webrtc`
reexporta esses tipos na API pública do crate `webrtc`.

Auditoria executada com o manifest desktop: `cargo metadata --locked`,
`cargo tree --workspace -i rtc`, `-i webrtc`, `--duplicates` e `--target all`.
O grafo resolvido contém 1.118 pacotes, uma versão de `rtc` (0.21.4), uma de
`webrtc` (0.21.4) e nenhuma dependência de origem Git. Isso descreve o grafo
do desktop, sem afirmar ausência de duplicações entre todos os pacotes.
As duas bibliotecas constam diretamente no desktop; `rtc` também é transitivo.
O histórico local dos manifests retorna 42fdd1a4 e 54566e13, ambos intitulados
Initial commit: não permite reconstruir individualmente a introdução de cada
mecanismo anterior.

Validação observada no host macOS arm64:

- `cargo fmt --manifest-path crates/desktop/Cargo.toml --check`: passou.
- `cargo check --manifest-path crates/desktop/Cargo.toml --locked`: passou,
  com avisos existentes.
- `cargo test --manifest-path crates/desktop/Cargo.toml --test webrtc_transport
  --test outgoing_video_timing --test remote_video_integrity`: 17 testes
  passaram; o loopback de transporte levou 0,44 s (tempo de teste, não latência
  audiovisual).
- A tentativa de testes unitários sem features adicionais encontrou erros
  de exports GPUI em `ui/chat/chat_list_item.rs` (`TestAppContext`,
  `VisualTestContext`, `run_test`). Isso é distinto da compilação normal.

Não foi obtida uma nova baseline audiovisual comparável. Os números anteriores
não demonstram melhoria após a migração. Não foram observados nesta revisão
Teams real, lobby, participantes remotos, dispositivos, qualidade visual,
efeitos, apresentação física, compartilhamento ou chamadas prolongadas.
Não há evidência suficiente para declarar os critérios de aceitação completos,
ausência de vazamentos ou latência não regressiva.

Resultados adicionais:

- Testes unitários com `--features gpui/test-support --bin
  superior-teams-desktop infrastructure::remote::meeting_rtc::`: 12 passaram
  (incluem os dois testes de controle, TURN e jitter). Somados aos 17 testes
  de integração acima, são 29 testes distintos aprovados.
- `cargo check --features dev-profiling --locked`: passou no host.
- Cross-check Linux x86_64, offline/locked: bloqueado em `glib-sys` e
  `gobject-sys`, pois pkg-config não possui sysroot de cross-compilation.
- Cross-check Windows MSVC x86_64, offline/locked: bloqueado nos builds
  nativos de `ring` e `tract-linalg`; `lib.exe` não está disponível no host.
  Esses resultados não validam nem invalidam o transporte nesses sistemas.
- `git diff --check`: passou. Nenhuma alteração em `vendor/` foi observada.

Os arquivos temporários `/tmp/superior-rtc-*.log`,
`/tmp/superior-rtc-metadata.json`, `/tmp/superior-rtc-duplicates.txt`,
`/tmp/superior-rtc-targets.txt` e `/tmp/superior-rtc-occurrences.txt` contêm
as saídas locais desta revisão e não são artefatos versionados.

A suíte unitária do adaptador também passou com
`--features gpui/test-support,dev-profiling` (12 testes), verificando a
configuração instrumentada. Essa repetição não aumenta a contagem de testes
distintos.


## Remoção da dependência direta de RTC

Para cumprir o requisito de não listar nem importar o crate `rtc` no desktop,
foi adicionado um patch de API para o pacote `webrtc` 0.21.4 em
`crates/desktop/patches/webrtc`. A cópia contém o código-fonte publicado do
WebRTC.rs e seus arquivos de licença; a mudança de código upstream limita-se a
reexportar os tipos de configuração já usados nas assinaturas públicas. O
manifest desktop seleciona essa cópia por `[patch.crates-io]`, remove sua
dependência direta `rtc`, e o código do desktop importa os tipos por
`webrtc::peer_connection`. O driver e o protocolo continuam implementados pelo
WebRTC.rs. Remova o patch local quando uma release oficial reexportar esses
tipos.


Validação após remover o import direto:

- A árvore `cargo tree -i rtc` mostra somente `webrtc -> rtc` e
  `superior-teams-desktop -> webrtc`; o metadata também lista apenas `webrtc`
  como dependência direta entre os dois pacotes.
- `rg` não encontrou `rtc::` nem uma entrada `rtc =` no código ou no manifest
  do desktop. Os imports internos da implementação WebRTC.rs permanecem dentro
  do pacote WebRTC, onde pertence o vínculo com o núcleo.
- `cargo check --locked` e `cargo check --features dev-profiling --locked`
  passaram com o patch local.
- Após a mudança, os 17 testes de integração e os 12 testes unitários do
  adaptador passaram novamente. `cargo fmt --check` e `git diff --check`
  passaram; `vendor/` segue sem alterações.
