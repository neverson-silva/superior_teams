# Gerenciamento de janelas

## Política

`ui/windowing/window_role.rs` define a política de apresentação e relacionamento
das janelas. A janela principal, o pré-ingresso e a reunião ao vivo são janelas
GPUI `Normal`, modeless, sem proprietário nativo e sem nível always-on-top por
padrão. Cada uma conserva seu próprio tamanho, movimento, minimização e ciclo de
vida. Pré-ingresso e reunião começam visíveis e focados porque são abertos por
uma ação explícita do usuário ou pela conclusão do ingresso.

Janelas de conversa destacada também usam `Normal` através das opções padrão
do GPUI. Autenticação e feedback continuam com modalidade de aplicação. Toasts,
avisos de chamada e notificações continuam usando suas políticas de popup ou
layer-shell; não devem entrar no ciclo de janelas normais.

`AppRoot` mantém os handles das janelas de pré-ingresso e reunião, enquanto a
entidade de reunião e a sessão de mídia permanecem sob propriedade do fluxo da
aplicação/backend. Fechar o pré-ingresso envia a intenção de cancelar. Fechar a
reunião envia a intenção de sair. Perder foco não executa nenhuma dessas
intenções. A notificação de ativação do pré-ingresso pode atualizar a lista de
dispositivos, mas não encerra nem reinicia a captura.

## Causa raiz confirmada no GPUI 0.3.0

- `WindowKind::Floating` cria um `NSPanel` no macOS; a janela deixa de seguir o
  caminho de janela normal do AppKit.
- No Windows, além do tipo GPUI, o adaptador local definia `GWLP_HWNDPARENT` para
  pré-ingresso e reunião. Isso cria uma janela owned, vinculada à janela
  principal para integração com o shell e minimização.
- No X11 e no Wayland, `Floating` pede ao GPUI que associe a janela transitória
  à janela principal/ativa (`WM_TRANSIENT_FOR` ou `xdg_toplevel.set_parent`).
- O pré-ingresso também era `ApplicationModal` fora do macOS. O adaptador
  bloqueava as demais janelas e a raiz GPUI adicionava um escudo de entrada,
  impedindo interação paralela com o app.

Essas propriedades são adequadas para diálogos e popups, não para superfícies
de reunião. Os tipos nativos de janela normal evitam esses vínculos: `NSWindow`
no macOS, `WS_EX_APPWINDOW` sem proprietário nativo no Windows e um `xdg_toplevel`
sem parent/transient hint no Linux.

## Transição para a reunião ao vivo

Após a conexão confirmar o ingresso, a raiz fecha o pré-ingresso e agenda a
abertura da reunião na próxima atualização GPUI. A transição não ativa nem eleva
a janela principal. A janela ao vivo é aberta uma vez, com seus controles e
decorações normais. Restaurar uma janela já aberta ainda é uma ação explícita e
usa as APIs de ativação/visibilidade disponíveis na plataforma.

## Validação

Os testes de `WindowRole` verificam que pré-ingresso e reunião permanecem
`Normal`, modeless, sem proprietário e sem topmost em macOS, Windows, Linux e
outros alvos. Essas asserções cobrem a política compartilhada; elas não
substituem a validação física de tiling, Spaces, Mission Control, taskbar,
Snap Assist ou comportamento dos compositores Wayland/X11 em cada sistema.
