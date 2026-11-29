# Auditoria da interface de conversas

## Evidência de referência

A inspeção combinou REA/Ghidra no executável arm64 do Teams para macOS, uma leitura estática dos recursos empacotados e a árvore de acessibilidade da janela nativa. A análise do binário confirmou o contêiner nativo. As regras abaixo vêm das observações de interface. A busca estática está em `ev_1796307f146abdfc817eb9fa3528ffb0f608279e86787678b4b459515581f2f0`. A captura nativa usada na comparação está em `ev_485afee93075a1f2a0bbcfe2fed4c794a8f0c0b4a8051c78dbdac5574c3dab09`.

| Propriedade | Observação |
| --- | --- |
| Corpo, balões e agrupamento | Na amostra web, corpo de 14 CSS px, peso 400, linha de 20 px, preenchimento de 6/15/8 px e intervalo de 2 px entre duas mensagens consecutivas agrupadas. As cores observadas foram `#292929` no balão recebido e `#2B2B40` no enviado. |
| Tipografia efetiva | A família declarada e a fonte realmente rasterizada são propriedades diferentes. A consulta de fontes renderizadas da amostra web voltou vazia. O nome real da fonte e os ajustes de antialiasing do cliente macOS continuam sem medição. |
| Cabeçalho e pin | Na janela nativa de 1.512 × 882 pontos, o cabeçalho media aproximadamente 61 pontos e a faixa da fixada, 41. O pin de imagem apresentava nome, resumo de mídia, data curta e menu. A árvore identificou as abas de Notas, Recapitular e Enredo naquela conversa. |
| Mídia, horário e envio | A área visível da imagem correspondia a cerca de 328 pontos de largura. O histórico mostrava dia da semana e hora na mensagem de dois dias antes. O recorte tinha um indicador circular ao lado da última mensagem própria. |
| Composer | Acessibilidade do Teams identificou Formatação, Emojis/GIFs/Adesivos, Anexar, Componentes de Loop e Enviar. Os recursos empacotados e a captura não estabeleceram as dimensões de todos os estados do editor. |

As medições CSS da amostra web e as observações em pontos da janela macOS descrevem ambientes diferentes. Consulte o [registro da primeira auditoria](./teams-dark-mode-audit.md).

## Implementação

- `ChatScreen.tsx`, `chat-ui-styles.ts` e `styles.css` compartilham a largura do histórico e do composer. A área responde à largura do painel. Nome do remetente e horário usam metadados mais discretos. Os balões recebidos e próprios preservam os respectivos cantos superiores retos e os raios inferiores existentes.
- `message-layout-policy.ts` normaliza a identidade do remetente e trata troca de autor, data, mensagens de sistema e exclusões como limites de grupo. Aplica um único indicador de envio confirmado na ponta recente do histórico e um indicador próprio para mensagens pendentes. O fluxo de reenvio existente continua disponível em falhas.
- `message-timestamp.ts` usa o calendário local e o FormatJS. Exibe hora hoje, ontem, dia da semana nos últimos seis dias e data curta para mensagens anteriores. Inclui o ano quando diferente e disponibiliza a data completa ao passar o mouse. O corte de seis dias é uma regra do SuperiorTeams.
- `MessageContentView.tsx` e `message-media-layout.ts` limitam prévias individuais a 320 × 240 CSS px, galerias a 128 × 112 por item e stickers a 120 × 120. Usam a proporção intrínseca, evitam ampliar imagens pequenas e reservam espaço durante a hidratação. O visualizador e a pausa de GIF usam o cache de mídia já existente.
- `MessageComposer.tsx` mantém o crescimento do editor e o envio pelo teclado. As ações ficam no fluxo do layout e passam para a segunda linha quando o painel estreita. A linha inferior aparece com o foco no textarea sem alterar sua altura. Imagens coladas usam o mesmo caminho de validação e envio que anexos de imagem.
- `ChatHeaderActionMenu.tsx`, `ChatTabs.tsx`, `PinnedMessageBar.tsx` e `PinnedMessagesDialog.tsx` usam as ações de conversa existentes. O cabeçalho apresenta Chat, Compartilhado, Apps e a criação de guias de site quando aplicável. A faixa de fixadas mostra a primeira mensagem retornada pelo provedor e abre o histórico na posição da mensagem. O backend preserva o cache por conta, serializa operações concorrentes e usa eventos para atualizar a lista nas janelas abertas.
- `message-translation.ts` restringe a opção do tradutor externo a mensagens com texto. Um clique explícito envia ao Bing Translator apenas o texto da mensagem, com URLs removidas e sem usar a configuração de idioma do SuperiorTeams. Citações, blocos de código e anexos ficam fora do texto enviado.

## Validação

- Capturei a mesma conversa real no modo escuro e em português brasileiro. As janelas tinham 1.512 × 882 pontos e o macOS produziu imagens de 3.024 × 1.764 pixels. A montagem exibe os painéis a 1×. O pixel diff da janela inteira mostrou diferença ponderada acima de 12/255 em 33,5% dos pixels. O valor inclui a barra lateral, as diferenças de texto e a posição dos elementos. As capturas têm conteúdo privado e ficam no diretório temporário da máquina, fora do Git.
- No SuperiorTeams aberto em macOS arm64, confirmei os horários com dia da semana, os cantos dos balões, a prévia de mídia, o indicador único **Enviada** e a consulta da fixada real de 19/11. Cliquei na faixa, confirmei no histórico a mensagem marcada como **Fixada** e voltei ao fim da conversa pelo botão de recentes.
- Em cenários locais de WebKit, conferi que o indicador de foco aparece ao entrar no campo, some ao navegar para um botão e mantém a altura do formulário. Também verifiquei os limites de largura de prévias e galerias, a pausa de GIF, a abertura do visualizador com o GIF pausado e a restauração de foco ao fechar.
- REA/Ghidra inspecionou o original. O binário de diagnóstico do SuperiorTeams excedeu o limite de 256 MiB da identificação de processos do REA. Usei a captura de janela do macOS e a árvore de acessibilidade para a segunda metade da comparação. A execução usou uma cópia local com símbolos reduzidos e assinatura ad hoc.
- O build do frontend e o pacote Tauri arm64 passaram. Foram executadas 87 verificações de frontend e três testes Rust focados em fixadas. O conjunto de frontend usou um resolvedor temporário para imports TypeScript sem extensão no Node. `git diff --check` passou. A checagem de tema preservou os 155 apontamentos já presentes sem acrescentar apontamentos, e o inventário do tema foi gerado em diretório temporário.

## Limites

- Recibos de leitura continuam dependentes da configuração e dos dados reais do Teams. A indicação **Enviada** representa confirmação de envio, sem inferir entrega ou leitura. [Contrato e política de recibos](../teams-api-reverse-engineering.md).
- Loop, Notas, Recapitular, Enredo, chamadas diretas da conversa e sugestões nativas de tradução precisam de integrações próprias. O tradutor externo continua disponível no menu de mensagens com texto. [Tradução no Teams](https://support.microsoft.com/en-us/teams/chat/translate-a-message-in-microsoft-teams).
- A consulta de fixadas pelo Graph retornou acesso negado na conversa de teste. A leitura alternativa autenticada usou o cliente `chatsvc::Pins` existente e retornou o mesmo pin visto no Teams. Fixar e desafixar continuam dependentes da autorização de escrita do Graph. A validação na conta usou apenas leitura e navegação. [Contrato de fixação do Graph](https://learn.microsoft.com/en-us/graph/api/chat-post-pinnedmessages?view=graph-rest-1.0).

## Barra de navegação

- A acessibilidade do Teams nativo confirmou a sequência Engage, Atividade, Equipes, Calendário, Chat, Chamadas e, após os aplicativos fixados na conta, OneDrive. A observação está em `ev_4732b698fb506d82db2f3d7fac8b312a046a78b6c9e5ecb9d13291333a834931`.
- O Ghidra inspecionou as strings do executável arm64 em `ev_2bfaa0727dc78112c245b22acc34b2fb6f79aa46999d969f396dbd9b2b676861`. O catálogo principal `Assets.car` tem 126 registros e 40 nomes distintos. A inspeção por nomes não identificou glifos de Engage, OneDrive ou chevrons. O inventário está em `ev_9175e315acc1a0deecd9acdff84815966c7ef3943a295fc2063fc68a314e091e`.
- O SuperiorTeams usa os chevrons e ícones de navegação oficiais da coleção Fluent UI System Icons 1.1.347, com licença MIT. A licença dos glifos de produto mostrados pelo cliente não foi confirmada. Os atalhos de Engage e OneDrive usam os ícones Fluent de comunidade e nuvem e abrem os portais oficiais por ação explícita. [Coleção Fluent](https://github.com/microsoft/fluentui-system-icons/tree/1.1.347) · [Licença](https://github.com/microsoft/fluentui-system-icons/blob/1.1.347/LICENSE).
- O build Tauri arm64 compilou os ajustes da barra. A abertura de uma segunda instância parou na trava exclusiva do banco local, que estava em uso por uma janela aberta. A inspeção visual do novo pacote ficou pendente.

## Equivalência com Fluent System Icons

A versão `2.0.347` de `@fluentui/react-icons` substitui os glifos copiados no menu do chat e na navegação. Comparei as silhuetas dos SVGs que estavam no repositório com as exportações oficiais renderizadas na mesma escala (128 × 128), usando a interseção sobre a união das máscaras de alfa. A identidade de um glifo no Teams foi verificada separadamente nos chunks de `Contents/Resources/trusted-ui/hashed-assets` do cliente macOS `26289.204.5281.6363`. Dez dos doze caminhos locais são idênticos aos empacotados. `Apps16Regular` e `PresenceAvailable20Regular` têm uma pequena diferença de coordenada no caminho local. [Pacote oficial](https://github.com/microsoft/fluentui-system-icons/blob/main/packages/react-icons/README.md).

| Origem | Exportações oficiais usadas | Resultado da comparação |
| --- | --- | --- |
| Menu do Teams | `Delete20Regular`, `Link20Regular`, `MoreHorizontal20Regular`, `Video20Filled` | Mesma silhueta na resolução analisada |
| Menu do Teams | `Alert20Regular`, `AlertOff20Regular`, `Apps16Regular`, `ChevronRight20Regular`, `MailUnread20Regular`, `PresenceAvailable20Regular`, `Star20Regular` | 98,99–99,97% de sobreposição |
| Abrir em nova janela | `WindowNew20Regular` | Mesmo significado e nome, com 87,9% de sobreposição |
| Desenhos locais de fluxo e ocultação | `Flow20Regular`, `EyeOff20Regular` | Equivalentes funcionais |
| Arquivo `teams-busy.png` | `PresenceBusy16Filled` | Disco equivalente. O token mantém o vermelho do PNG |
| Arquivo `teams-available.png` | `PresenceAvailable16Filled` | Mesmo estado, com o visto vazado |
| Arquivo `teams-away.png` | `PresenceAway16Filled` | Mesmo estado, com o relógio vazado |
| Arquivo `teams-do-not-disturb.png` | `PresenceDnd16Filled` | Mesmo estado, com o traço vazado |
| Ícone do Teams extraído de `AppIcon.icns` | — | Preservado na autenticação e na inicialização. A biblioteca não oferece a marca do produto |

Os recortes dos indicadores preenchidos usam o fundo do selo de presença para preservar o contraste. Os quatro PNGs de presença foram confirmados no catálogo `Assets.car` como recursos de 32 × 32 px a 2× em `ev_bb3a6abbb66867ab8987bc596fbba39eea2363dae0041fcaca3fa9aeecfd9876`. Os 12 glifos da barra vieram da coleção Fluent pública e agora são importados pelo pacote. Os atalhos de Engage e OneDrive continuam com `PeopleCommunity24Regular` e `Cloud20Regular`, sem correspondência de marca na biblioteca. A busca também não encontrou a marca do LinkedIn. [Catálogo Fluent](https://github.com/microsoft/fluentui-system-icons).
