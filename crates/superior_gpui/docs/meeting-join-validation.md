# Validação do ingresso e do relay Teams

Validação local em macOS, em 12 de dezembro de 2026. Transporte: `webrtc` e `rtc` 0.21.3. O checkout `vendor/teams-linux-rs-main` foi consultado como referência de sinalização; não foi adicionado como dependência. Nenhuma dependência `libwebrtc` foi introduzida.

## Falha reproduzida

A criação da reunião retornava HTTP 201. A subscrição da conversa e o envio da oferta também tinham sucesso, mas a coleta ICE terminava sem candidatos. Antes da validação da oferta, isso só aparecia como falha de transporte após aproximadamente 30 segundos.

Uma solicitação Allocate sem credenciais ao relay retornou `300 Try Alternate`, com `ALTERNATE-SERVER`. O cliente TURN da versão instalada não segue essa resposta: `rtc-turn/src/client/mod.rs` trata a primeira resposta como desafio de autenticação do mesmo servidor, e `webrtc/src/peer_connection/transport/turn_relayer.rs` encerra a coleta quando a alocação falha. A presença de HTTP 200 na sinalização não comprovava conexão de mídia.

## Correção

- `meeting_rtc::resolve_relay_server`: descoberta limitada a quatro servidores, com detecção de ciclos, correlação de transação, validação de resposta e timeout. O probe não envia credenciais. A alocação autenticada, ICE, DTLS, SRTP e os sockets da chamada continuam sob responsabilidade de `webrtc`/`rtc`.
- `fetch_relay_grant`: seleção inequívoca da credencial do realm `rtcmedia`.
- `RtcPeer::create_offer`: recusa uma oferta cuja coleta terminou sem candidato relay.
- `MeetingCall::join` e `meeting_protocol`: preservação do destino e da conversa durante o ingresso, suporte a convites `/meet/` e `/l/meetup-join/`, sem leave intermediário entre resolução e oferta de mídia. Áudio e vídeo permanecem nas modalidades negociadas.
- `MeetingCall::run`: falha de transporte retorna erro e executa a limpeza da chamada, em vez de ser contabilizada como encerramento bem-sucedido.
- A apresentação da falha passa pelo catálogo de localização. O diagnóstico opcional inclui estados e contadores, sem registrar SDP, endereços ICE ou credenciais.

A semântica de redirecionamento está descrita na [RFC 8489, seção 10](https://www.rfc-editor.org/rfc/rfc8489.html#section-10) e na [RFC 8656](https://www.rfc-editor.org/rfc/rfc8656.html).

## Evidências de execução

Fluxo: Reunir agora → pré-ingresso → ingressar, sem convidados, com áudio do computador selecionado, câmera e microfone desligados.

| Observação | Antes | Após a correção |
| --- | --- | --- |
| Descoberta do relay | Redirecionamento não seguido | `300` → `401` no servidor alternativo; `401` é o desafio esperado |
| Candidato local relay | Nenhum | `type=Relay protocol=Udp` |
| Transporte | Falha ou oferta recusada por ausência de relay | `ice=Connected dtls=Connected` |
| Par ICE | Sem conexão | `state=Succeeded nominated=true` |
| Tempo de ingresso | Não conectou | 10,53 s na execução com as modalidades finais Audio/Video |
| Permanência e saída | Falha antes de conectar | Cerca de 148 s conectado, seguido por `leaving`, `ended` e `meeting_complete outcome=ok` |

Outra execução conectou em 10,86 s e permaneceu conectada por cerca de 63 s até a saída voluntária. Esses tempos são observações de duas execuções, não benchmarks estatísticos. Os contadores DTLS e ICE comprovam conexão de transporte, não qualidade de áudio ou vídeo com outro participante.

Após autorização do usuário para trazer a aplicação à frente, uma terceira execução, com o mesmo binário final, conectou em 11,28 s. A janela exibiu o participante local e o cronômetro avançou de 00:05 para 00:19. A captura controlada foi salva localmente em `/tmp/superior-gpui-meeting-joined.png`; não foi incluída no repositório. A captura anterior em segundo plano mostrava uma imagem desatualizada; a repetição com a aplicação à frente validou a apresentação do estado conectado sem exigir outra alteração de UI.

Compilação local concluída com `cargo check` e `cargo build` (`CARGO_INCREMENTAL=0`, após falha do cache incremental do compilador). `rustfmt --check` passou nos adaptadores de protocolo e RTC; `git diff --check` passou. Não foram executadas suítes automatizadas nesta investigação.

## Limites

Chamadas com outro participante, câmera/microfone ativos, Windows e Linux ainda não foram validados nesta correção. A atualização visual de janelas totalmente cobertas não foi caracterizada além da diferença entre as capturas descritas acima. O suporte a convites modernos foi revisado no código e compila, mas a execução real acima utilizou o convite produzido por Reunir agora.

Para repetir o diagnóstico, iniciar o binário atualizado com `SUPERIOR_MEETING_TRACE=1`, repetir o mesmo fluxo e verificar os eventos `meeting_turn_discovery`, `meeting_rtc_candidate`, `meeting_rtc_stats` e `meeting_state`. Encerrar a chamada normalmente antes de reiniciar o processo.

## Transição do pré-ingresso para a reunião

O clique em Ingressar agora passa a manter a janela de pré-ingresso aberta, com “Conectando…”, durante a criação e a conexão da chamada. A transição usa o estado `connected` da tentativa identificada pelo mesmo request ID; a confirmação de uma tentativa antiga não pode abrir a janela de uma nova tentativa.

`AppRoot::handle_meeting` inicia a conexão, enquanto `AppRoot::sync_backend` inicializa a view da reunião com estado, participantes e mídia confirmados antes de fechar o pré-ingresso e solicitar a janela da reunião. A ordem de fechamento e abertura preserva a política de janelas nativas usada no Linux. A última imagem de preview pode permanecer durante a transferência da câmera para o pipeline da chamada, sem manter duas capturas. Uma falha de conexão devolve o erro ao pré-ingresso e restaura o preview da câmera quando habilitada.

Cancelar remove a tentativa pendente da UI e solicita Leave. Se a preparação da chamada ainda não terminou, o fechamento do canal de comandos também impede que `MeetingCall::run` inicie captura ao terminar essa preparação. Se a chamada já está conectando, Leave encerra o processamento existente.

Validação manual no macOS, no mesmo fluxo sem convidados e com câmera/microfone desligados:

- Durante a sinalização, a lista de janelas continha somente a janela principal e o pré-ingresso em “Conectando…”. Captura: `/tmp/superior-prejoin-connecting.png`.
- O transporte confirmou `connected` aos 10,15 s. O evento `prejoin_transition phase=live_ready call_state=connected` ocorreu depois dessa confirmação. A janela da reunião abriu com o participante local e o cronômetro ativo, sem apresentar a espera de conexão. Captura: `/tmp/superior-prejoin-ready.png`.
- Outra tentativa foi cancelada enquanto conectava, antes de `connected`. Ela terminou com `meeting_complete outcome=ok`, sem evento de transição para live. Após o encerramento, permaneceu apenas a janela principal.
- `cargo check`, `cargo build` e `git diff --check` concluídos. O retorno de erro ao pré-ingresso e a transferência de câmera foram revisados no código; não foi forçada uma falha de rede nem utilizada câmera ativa nessa validação. Suítes automatizadas e execução em Windows/Linux não foram realizadas para essa alteração.
