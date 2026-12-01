# Fronteira RTC e futura interoperabilidade Teams

## Escopo da primeira engine

O primeiro milestone é standalone e não ingressa em chamada Teams, não autentica no Graph e não chama endpoints privados. A engine define uma interface de transporte de mídia e valida localmente captura, áudio, vídeo, codecs e composição. Sinalização e sessão Teams não são requisito para validar câmera/áudio/renderer.

## Estado observado no app

O app atual executa `calling::CallEngine` em Rust sobre fork nativa `libwebrtc`/`webrtc-sys`. Há lógica de Sdp, ICE, tracks, renegociação, TURN e media control. A sinalização usa Trouter/Flightproxy, rotas `/api/v2/epconv` e `/api/v2/ep`, SDP `application/sdp-ngc-1.0` e mensagens Teams. Graph aparece em identidade e outros recursos, mas não substitui esse protocolo de chamada. Ver [AUDIT.md](AUDIT.md) e [TECHNOLOGY_RESEARCH.md](TECHNOLOGY_RESEARCH.md).

Os fontes de `calling` e da fork WebRTC são referências locais ignoradas pelo Git no estado auditado. Antes de qualquer futura integração, versões e origem devem ser reprodutíveis e revisadas.

## Separação de contratos

- **Teams application adapter (futuro):** autenticação, resolve meeting, signaling, SDP/ICE relay grants, roster e comandos específicos do Teams.
- **RTC transport contract (engine):** iniciar/encerrar sessão transport, adicionar/remover tracks, publicar áudio/vídeo codificado, assinar tracks, receber stats/eventos e reportar falhas.
- **Native media engine:** captura, processamento, codec, compositor, dispositivo e buffers GPU.

O contrato não deve expor tipos Tauri/React/Teams em `media-core`. A integração futura converte mensagens Teams para operações RTC; frames e PCM seguem dentro da engine.

## Candidatos de transporte

1. **libwebrtc adapter:** caminho mais próximo ao engine atual e principal baseline de compatibilidade, mas fork e cópias de frame precisam ser isoladas; não herdar automaticamente toda captura/render da lib.
2. **webrtc-rs adapter:** candidato Rust-first, exige validar codec/media integrations, congestion control e interop Teams.
3. **str0m adapter:** candidato sans-I/O; o próprio projeto lista TURN, captura/encode/decode e render de áudio como fora do escopo do core, então demanda subsistemas separados.
4. **GStreamer `webrtcbin`:** pipeline integrado possível, com runtime/plugin footprint e Rust/C integration a avaliar.

Nenhum candidato é selecionado como compatível com Teams só por implementar WebRTC genérico. A interface permite experimento sem amarrar o core.

## Gates para futura integração

Antes de conectar ao app, comparar contra a engine atual em chamadas autorizadas e documentar:

- chamada 1:1, grupo, reunião e reunião com entrada por link;
- codecs e parâmetros SDP realmente negociados, tracks/mids, extensões RTP/RTCP e feedback;
- ICE/TURN, rede restrita, troca de rede, ICE restart e reconexão;
- renegociação de câmera, screen share, vídeo remoto e áudio do sistema;
- roster, mute/unmute, leave/end, DTMF/ações e recuperação após erro;
- estabilidade de sessão prolongada e métricas de áudio/vídeo;
- comportamento de suporte por OS e backend selecionado.

Os protocolos não serão reimplementados nem alterados nesta fase documental. Testes de interoperabilidade reais só vêm após o standalone media path e não são substituídos por mock/unit tests.
