# Auditoria da experiência dos participantes em reunião

Esta matriz registra o estado atual do Superior Teams GPUI, as evidências no
código e o que ainda depende de validação em uma reunião real. A referência
visual é o screenshot fornecido pelo usuário. Os detalhes internos do Teams
original não são tratados como comprovados quando não há evidência direta.

## Matriz de evidências

| Recurso | Implementação atual e evidência | Lacuna ou validação pendente |
|---|---|---|
| Atividade de fala local | `AudioProcessor::analyze_voice_activity` recebe PCM do microfone antes da mistura. O adaptador macOS mede RMS somente do microfone e consulta o processador existente. `MeetingCall` impede destaque quando o microfone local está fechado. Ver `native-media-engine/crates/media-core/src/processing.rs`, `native-media-engine/crates/media-platform/src/adapters/macos/call_audio.rs` e `superior_gpui/src/application/meeting_call.rs`. | Não foi observado durante uma chamada. Se o processador de efeitos não estiver disponível, a aplicação usa RMS de microfone como fallback. |
| Atividade de fala remota | O adaptador WebRTC lê o bit de voz da extensão RFC 6464 negociada; o SSRC é associado ao participante pelo roster antes da mixagem. O tracker mantém estado por participante, usa 4 pacotes para ativar e 450 ms para liberar, permitindo sobreposição. Participantes silenciados ou com mute desconhecido não são destacados. Ver `superior_gpui/src/infrastructure/remote/meeting_rtc.rs` e `superior_gpui/src/application/meeting_call.rs`. | A detecção depende de a extensão RFC 6464 estar negociada e do mapeamento de SSRC estar presente. A disponibilidade e a resposta visual ainda precisam ser confirmadas numa chamada real. |
| Microfone | O estado local vem do estado efetivo da captura; o remoto vem do roster. `meeting_protocol::participant_microphone_muted` reconhece mute explícito no participante, endpoints, estado do endpoint e streams de áudio; um endpoint explicitamente aberto prevalece sobre endpoints mutados. A projeção preserva `Unknown`, `Open` e `Muted`, e o overlay só desenha o ícone de mute quando confirmado. Ver `superior_gpui/src/infrastructure/remote/meeting_protocol.rs`, `superior_gpui/src/ui/app/root/projection_meeting.rs` e `superior_gpui/src/ui/meeting/meeting_live.rs`. | Mudanças reais de mute/unmute de participantes não foram observadas nesta sessão de validação. |
| Câmera e vídeo | A projeção separa câmera habilitada da recepção de frames. O estado distingue vídeo indisponível, aguardando primeiro frame, recebendo e interrompido; os frames expiram e a UI usa `ObjectFit::Cover` dentro do quadro. Ver `superior_gpui/src/application/meeting_call.rs` e `superior_gpui/src/ui/meeting/meeting_live.rs`. | O código prepara nove recebedores, mas agrupa os MIDs 2–10 num `x-multi-stream` e não associa as fontes remotas por MID. O GPUI também não envia a seleção de `sourceId` para esses slots. Não há transição real de vídeo validada. |
| Seleção e associação de vídeo remoto | `meeting_rtc::spawn_remote_track` publica `packet.header.ssrc` como `source_id`; `video_sources_from_roster` indexa participantes pelo `mediaStreams[].sourceId`; `meeting_call` compara os dois valores diretamente. A referência somente leitura `teams-linux-rs-main` mantém `(MID, streamMsid)` por slot e envia `controlVideoStreaming`/`applyChannelParameters` com o `sourceId` do roster. Ver `meeting_rtc.rs:882`, `meeting_call.rs:1854-1878, 3150-3197`, `teams-av/src/engine.rs:25-32, 591-608, 1070-1080` e `native_call.rs:2248-2255`. | Os contratos distinguem SSRC RTP de `sourceId`/`streamMsid`; o mapeamento por igualdade no GPUI não é confiável. O GPUI não processa atualmente o link remoto `applyChannelParameters`/`controlVideoStreaming`, necessário para assinar as fontes da galeria. A associação correta precisa percorrer MID → fonte selecionada → participante. |
| Avatar e fundo | A projeção consome o cache compartilhado de perfis. Fotos são circulares e centralizadas; a paleta é derivada uma vez do conteúdo da imagem e cacheada pelo hash dos bytes. A extração aceita `data:` e arquivos `file://` somente dentro do cache de avatares do app, com limite de leitura. Mudanças de perfil e da foto autenticada reprojetam os tiles. O fallback usa paleta determinística por participante. Ver `superior_gpui/src/ui/app/root/projection_meeting.rs`, `superior_gpui/src/ui/app/root/backend_sync.rs`, `superior_gpui/src/infrastructure/local/avatar_cache.rs` e `superior_gpui/src/ui/meeting/meeting_live.rs`. | A captura confirma paleta quente individual derivada da foto. A amostra equivalente ficou `#2E221D` contra `#3C2E24` na referência: a família de cor e individualização estão presentes, mas a luminosidade ainda não é pixel idêntica. |
| Qualidade de conexão | Estatísticas RTP recebidas são mapeadas por fonte para participantes remotos. Receiver reports alimentam o tile local. Sem estatísticas, o indicador fica desconhecido; os níveis são heurísticas documentadas no código. Ver `superior_gpui/src/infrastructure/remote/meeting_rtc.rs` e `superior_gpui/src/application/meeting_call.rs`. | O mapeamento remoto também depende de SSRC e `sourceId` pertencerem ao mesmo espaço de identificadores. Até corrigir a associação por MID, métricas por participante podem não chegar ao tile. Os níveis e a semântica ainda não foram calibrados contra uma chamada real. |
| Identificação e atividade visual | Nome, indicador de mute, barras de conexão e borda de fala são compostos sobre o tile. A borda de fala é uma camada absoluta com token de tema, portanto não altera a geometria do tile. Ver `superior_gpui/src/ui/meeting/meeting_live.rs` e `superior_gpui/src/ui/theme.rs`. | A captura mostra mute local e composição estática. Atividade de fala e a borda ainda não foram verificadas em estados equivalentes nos dois clientes. |

## Diferença em relação ao código em `HEAD`

O baseline abaixo é o código versionado consultado nesta auditoria. Ele mostra
que várias capacidades já existiam; as mudanças do worktree refinam as lacunas
indicadas, sem reivindicar a autoria dessas capacidades preexistentes.

| Recurso | Baseline em `HEAD` | Lacuna observada | Solução no worktree atual |
|---|---|---|---|
| Fala local | Já havia VAD no adaptador macOS. | O fallback de atividade usava RMS do pacote final, podendo incluir efeitos ou mistura. | O contrato acrescenta RMS de microfone separado e VAD pelo `AudioProcessor` existente; o estado local também respeita mute efetivo. |
| Fala remota | Já havia RFC 6464, tracker por participante e filtro de mute. | Faltava prova em chamada real; participantes ausentes deixavam entradas inativas no mapa do tracker. | Mantém fonte pré-mixagem e estabilização, e remove estado dos participantes indisponíveis ao reconciliar o roster. |
| Microfone | Já havia enum `Unknown/Open/Muted` e projeção do mute. | Semântica de UI já estava modelada; transições reais não tinham evidência nesta auditoria. | Preserva os estados e mantém a regra de não destacar participantes mutados ou desconhecidos. |
| Câmera/vídeo | A apresentação era selecionada pelo booleano `camera_enabled`. | Câmera ligada podia ser confundida com frame pronto; não havia estado explícito para espera/interrupção. | Acrescenta `ParticipantVideoPresentationState` e mostra vídeo apenas enquanto há frame atual. |
| Avatar/fundo | Já havia foto circular, fallback e cor baseada na imagem. | A chave de cache usava endereço do conteúdo; o fallback da imagem podia ficar vazio. | O cache usa hash do conteúdo e o fallback mantém iniciais sem alterar a geometria. |
| Conexão | Estatísticas de fluxos recebidos eram associadas a participantes remotos. | O tile local não recebia métricas pelo mesmo caminho. | Consolida uma leitura de estatísticas e agrega receiver reports de saída para o participante local. |
| Borda de fala | A borda era aplicada diretamente ao tile. | A espessura da borda podia alterar suas dimensões. | A borda é desenhada numa camada absoluta, preservando a geometria. |
| Contrato de áudio | `VoicePacket` só expunha RMS geral; `AudioProcessor` não oferecia atividade de fala. | O consumidor não conseguia distinguir nível do microfone do nível pós-processamento. | Adiciona `microphone_rms` e um método default de análise ao contrato compartilhado; somente o adaptador macOS foi ligado nesta etapa. |

## Contratos e plataformas

O contrato compartilhado de áudio define `microphone_rms` opcional no pacote de
voz e um método default `AudioProcessor::analyze_voice_activity`, preservando
uma implementação neutra para plataformas que ainda não fornecem VAD. Nesta
etapa, a captura/VAD foi ligada somente ao adaptador macOS. Não foram alterados
adaptadores nativos Linux ou Windows.

Os crates compartilhados `media-core` e `media-application` passaram em
`cargo check` para `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc` e
`x86_64-pc-windows-gnu`. Isso valida os contratos compiláveis, não a execução
de mídia nesses sistemas.

Como referência somente leitura, `vendor/teams-linux-rs-main/crates/teams-av/src/engine.rs`
expõe estatísticas RTP agregadas de entrada e saída. Não foi encontrada ali
uma fonte de active-speaker individual que substitua os metadados de áudio
associados a cada fluxo. A recepção de vídeo reserva nove slots de galeria e
associa `source_stream_id` à posição de recepção; o GPUI também oferece nove
linhas `recvonly` (MIDs 2–10), mas associa a fonte de vídeo ao participante pelo
roster. A estrutura de recepção está alinhada em quantidade e responsabilidade;
isso não confirma a recepção de frames nesta execução.

## Verificações executadas

- `cargo check --manifest-path crates/superior_gpui/Cargo.toml --bin superior-teams-gpui`: passou no macOS.
- `cargo test --manifest-path crates/superior_gpui/Cargo.toml --bin superior-teams-gpui participant_ -- --nocapture`: 21 testes passaram, cobrindo atividade de fala, estados de mute, áudio por participante, qualidade de rede, projeção de câmera, avatar/cache e parser de mute do roster.
- `cargo test --manifest-path crates/native-media-engine/tests/Cargo.toml --test audio_contracts`: 15 testes passaram, incluindo compatibilidade do hook VAD opcional.
- `cargo test --manifest-path crates/native-media-effects/Cargo.toml --test voice_activity_tests`: 1 teste passou para o detector VAD no adaptador macOS.
- `cargo build --manifest-path crates/superior_gpui/Cargo.toml --bin superior-teams-gpui`: passou após a correção do gatilho de reprojeção e suporte a `file://`.
- `rustfmt --edition 2024 --check` nos arquivos Rust alterados e `git diff --check`: passaram.

Essas verificações não substituem a captura e comparação visual da reunião real descritas abaixo.

## Captura pós-recompilação e comparação visual

Em 2026-12-12, após recompilar e reiniciar o Superior Teams para validar as
correções em execução, foram capturadas as janelas pelo ScreenCaptureKit, em
escala 1:

- Screenshot de referência do Teams original fornecido pelo usuário: 1200 × 766,
  `/Users/neverson/Library/Application Support/orca/agent-session-attachments/eb0a432e-c86e-4a03-894a-c6f1ae1e2afe/orca-paste-1797085773807-899e5966-bf20-475f-8c6c-023f34fc4d65.png`.
- Teams original ao vivo: 1492 × 862,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/d04ab06f-517b-4a96-ad6a-9fb1b837264a-screenshot.png`.
- Teams original após o reinício do Superior: 3076 × 1816,
  `/tmp/teams-original-active-after-superior-restart.png`. A árvore de
  acessibilidade confirma 2 participantes, ambos silenciados, e o controle da
  câmera em estado desligado.
- Superior Teams recompilado antes da correção do `file://`: 1180 × 780,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/15965afc-3e7e-4c94-80dc-0b7332fc9322-screenshot.png`.
- Superior Teams após a correção e reingresso: 1180 × 780,
  `/var/folders/6k/hbcw2f017l3glgymldtl3qsh0000gn/T/orca-computer-use/d96cbe67-aac9-42ba-a0bb-9bb6c7d5e97d-screenshot.png`.

As capturas finais mostram dois participantes no Superior: “teste original”
com iniciais e Neverson com foto circular e mute local confirmado. Ambos estão
sem vídeo recebido nessa sessão. O screenshot da referência mostra o mesmo
avatar local no tile quente e outro participante com tile teal e borda roxa.

A primeira captura pós-reinício ainda mostrou o fallback: na mesma posição
relativa do tile local, a amostra foi `#1C3136`. A investigação encontrou duas
causas: a foto autenticada não acionava nova projeção quando apenas ela mudava,
e a foto persistida pelo adaptador Graph chegava como URL `file://`, formato que
a extração de cor não decodificava. O sincronizador agora reprojeta os
participantes quando a foto autenticada muda. A leitura de imagem em disco é
limitada a arquivos canônicos dentro do diretório de cache de avatares do app,
e a chave do cache de paleta usa o conteúdo da imagem.

Na captura final, comparando a mesma posição relativa do tile local, o ponto
da referência em `(40, 120)` é `#3C2E24`; o ponto correspondente no Superior
em `(643, 143)` é `#2E221D`. A média da pequena região de fundo foi `#3B2F23`
na referência e `#2E221C` no Superior. A correção removeu o fallback teal e
produziu a paleta quente individualizada; ainda há diferença de luminosidade
e saturação em relação à referência. Não foi possível validar o algoritmo
proprietário do Teams; a paleta derivada da foto é uma aproximação explícita.

As capturas não têm a mesma disposição nem o mesmo número de pessoas da
referência de três participantes, portanto a diferença pixel a pixel da tela
inteira não é válida. A comparação por região valida avatar circular, fallback
de iniciais, fundo individual e mute local. Atividade de fala, mute remoto,
speakers simultâneos, primeiro frame de vídeo, interrupção/recuperação e
qualidade da conexão permanecem sem evidência ao vivo: a reunião disponibilizada
está sem fala audível e sem vídeo recebido no Superior.

Depois da confirmação do usuário de que a compilação mais recente estava pronta,
o Superior foi reiniciado em 2026-12-12. A tela principal reabriu com o banner de
chamada remota visível. Ao acionar o ingresso, o macOS abriu um diálogo do
Chaves solicitando a senha local do chaveiro `login`. O usuário autorizou a
liberação do Chaves e a validação continuou sem ligar câmera ou microfone.

## Validação depois da liberação do Chaves

Na captura ao vivo de 2026-12-12, o Teams Web em Vivaldi mostra uma reunião
ativa com dois participantes. O tile principal exibe o avatar local; o tile
menor mostra vídeo recebido do participante `teste original` e o ícone de
microfone silenciado. Essa imagem confirma que a reunião oferece um fluxo de
vídeo remoto durante a tentativa.

Após a liberação do chaveiro, a janela atual do Superior mostra a conversa
“Reunião com Neverson Bento da Silva”, sem janela de reunião aberta e sem tiles.
O processo do Superior continua vivo, mas não está conectado à reunião nesta
captura. A janela do Teams Web permanece ativa. Assim, não foi possível comparar
os tiles do binário recompilado nessa etapa, nem atribuir a ausência de vídeo a
negociação, track, decoder ou UI: o limite observado está antes da apresentação
dos participantes, pois a chamada não está aberta no Superior.

O trace opcional `SUPERIOR_MEETING_TRACE=1` permanece habilitado no processo
atual e não registra nomes, URLs, tokens ou SSRCs em claro. O último trace de
ingresso recolhido anteriormente mostrou ICE conectado e somente uma track
Opus aberta; não mostrou track H.264, access unit, mapeamento de fonte de vídeo
ou frame publicado. Como esse trace é de outra tentativa e o app agora está no
chat, ele não prova uma falha de decoder ou da UI na sessão atual.

A captura REA nativa foi tentada com PID/janela do processo, mas o provider
macOS recusou a observação por não conseguir validar o horário de início do
processo. A captura visual atual foi feita pelo CUA e confirma apenas a tela
principal do Superior; a sessão REA não foi usada como evidência de estado de
mídia.
