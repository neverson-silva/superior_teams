# Reuniões: análise do cliente e limites de integração

## Caminho implementado

- `Reunir agora` no calendário cria uma reunião Graph sem depender de um chat. No cabeçalho de um chat, cria a reunião com os participantes disponíveis daquela conversa.
- O app abre `meeting.html` em uma janela Tauri independente. Essa tela pede acesso de câmera/microfone no momento do pré-ingresso, mostra a câmera local, permite selecionar câmera e microfone detectados e encerra as tracks ao fechar a janela.
- A captura e as seleções nesta janela servem somente para verificar a prévia local. Ao abrir o Microsoft Teams, o usuário confirma os dispositivos da chamada; a aplicação não finge transferir preferências que o link `joinWebUrl` não carrega.
- A prévia é limitada a 1280×720 e 24 fps, sem canvas, gravação, cópia de frames ou efeitos de vídeo executados pelo Superior Teams.
- “Continuar no Teams” abre o `joinWebUrl` validado pelo comando nativo existente e fecha a prévia. A chamada real e os controles ao vivo ficam no cliente Microsoft Teams ou no Teams para Web iniciado pelo sistema. A tela `LiveMeetingScreen.tsx` permanece sem conexão com mídia e não é apresentada como uma chamada real.

## Evidência estática do Teams instalado

O bundle analisado é o Microsoft Teams com identificador `com.microsoft.teams2`. Os recursos `trusted-crates/app-desktop/hashed-assets` incluem chunks locais comprimidos; o código analisado não equivale à implementação completa do serviço de reunião.

REA analisou estaticamente o chunk `6981-3087cb88a31a16cf.js.gz` (descomprimido somente em `/tmp`). O parser observou 49.795 nós AST, 59 módulos e 107 fatos no resumo selecionado, mas a cobertura semântica ficou parcial e limitada por orçamento. Entre os símbolos desse chunk constam:

- `VideoEffectType`: desligado, desfoque padrão/leve/experimental, substituição de fundo, zoom/limpeza de quadro branco e detecção de movimento.
- `AiModelType`: detecção de língua de sinais e rastreador de landmarks.
- Diagnósticos de mídia como iluminação da câmera, eco, nível de voz, música e supressão de fala de fundo.
- Estados de erro de controle de avatar, inclusive avatar não configurado e permissão negada.

Outros recursos do bundle citam a ação de pré-ingresso “efeitos e avatares”, wrappers de painel de efeitos da câmera e abas de avatar em reunião. Esses nomes confirmam que o Teams tem fluxos próprios para tais recursos; o chunk não revela sozinho a UI completa, o catálogo de efeitos, os serviços remotos, o modelo de GPU nem o protocolo de mídia. Portanto, esses efeitos não foram imitados na prévia local.

O binário universal foi afinado para arm64 em `/tmp/MSTeams-arm64`. A tentativa REA de abrir esse Mach-O com o provedor explicitamente selecionado `ghidra` foi recusada porque o processo MCP atual não recebeu `GHIDRA_INSTALL_DIR`. O valor já está presente na configuração local do Codex; REA precisa ser reiniciado para herdar essa configuração. Nenhum fallback Hopper foi selecionado.

## Limites por sistema operacional

- **macOS**: o bundle recebe `NSCameraUsageDescription` e `NSMicrophoneUsageDescription`. O Teams original gerencia a chamada e os efeitos no próprio cliente.
- **Windows**: o WebView2 trata os pedidos de prévia; o ingresso usa o cliente Teams associado ao link ou o navegador do sistema.
- **Linux**: a política do app permite câmera/microfone apenas na janela local `meeting-*`, pois no WebKitGTK a resposta padrão do Tauri é negar mídia. Xorg/Wayland, PipeWire, permissões do ambiente e drivers ainda precisam de validação em cada combinação.
- **Linux**: o ingresso depende do Teams para Web em navegador suportado. A Microsoft documenta Edge e Chrome em Linux, mas informa que compartilhamento de tela no Teams para Web não é atualmente suportado no Linux. Logo, não é possível prometer reunião com compartilhamento 100% funcional em Xorg/Wayland, com ou sem PipeWire, apenas pela implementação do Superior Teams.

## Próxima etapa para uma sala realmente própria

Uma sala desenhada e controlada pelo Superior Teams precisaria de um SDK/plano de mídia e sinalização oficialmente suportado, credenciais/serviço de tokens, permissões por sistema, compartilhamento de tela por portal no Linux e testes em hardware real. O endpoint Graph `onlineMeetings` usado aqui cria metadados e link; ele não fornece mídia de áudio/vídeo nem substitui esses serviços.
