Implementar o item 1 da migração Qt→GPUI: busca Ctrl/Cmd+F em qualquer página principal, reutilizando o painel e estado de pesquisa existente.

Escopo permitido: apenas crates/superior_gpui/src/ui/app/root.rs, crates/superior_gpui/src/ui/app/root/render.rs e crates/superior_gpui/src/ui/chat/mod.rs. Não edite outros arquivos.

Referência Qt: crates/superior_qt/ui/qml/AppWindow.qml:1761-1762 e 2918-2958. O atalho na janela principal abre o painel de busca da conversa, foca o campo e a digitação muda somente selectedTab para chat, não page. O GPUI já registra FocusConversationSearch em root.rs e chama ChatView::open_conversation_search no render.rs, mas esse estado é renderizado somente dentro de ChatView, que não está visível quando a página é Calendar/Teams. Mova/componha o painel existente como overlay global do shell, sem duplicar controles/estado nem trocar page. Preserve o comportamento quando selecionado o resultado e o fluxo atual de intents.

Sem backend, sem nova funcionalidade, sem corrigir outros bugs. Use GPUI 0.2.2 APIs. Se algum comportamento equivalente não tiver suporte, anote no ponto apropriado do código o limite da versão e deixe a integração preparada para substituição.

Não edite better-teams/ nem rusty-teams-main/. Não rode testes. Revise o escopo e rode rustfmt --check nos arquivos alterados. Informe arquivos, linhas e evidência.
