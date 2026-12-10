Implementar o item 2 da migração Qt→GPUI: paridade de abertura, geometria e aparência dos menus de opções de equipe/canal no Teams.

Escopo permitido: apenas crates/superior_gpui/src/ui/teams/mod.rs. Não edite outros arquivos.

Referência Qt: crates/superior_qt/ui/src/main.rs:65 fixa o estilo Basic. AppWindow.qml:2759-2773 declara Menu de equipe/canal sem popupType, x/y ou tamanho explícito e abre por Menu.open() nas linhas 2266-2278. Qt 6.12 Basic Menu default tem fundo de 200 px e MenuItem default do estilo. Inspecione o código Qt 6.12 instalado ou a implementação Basic correspondente para determinar comportamento default do Popup.Item antes de posicionar. Migre os menus GPUI de um overlay central de 300 px com scrim para menu GPUI semelhante ao popup Qt, sem inventar ancoragem ao cursor/botão se o Qt não fizer isso. Preserve exatamente ações e sua ordem já alinhadas no passe anterior e os enabled states. Preferir abstração GPUI local que permita substituir futuramente por API nativa do framework.

Sem backend, sem nova funcionalidade, sem corrigir outros bugs. Se posicionamento exato depender de captura Qt em runtime indisponível, deixar código GPUI portátil próximo ao comportamento default dedutível, com comentário conciso identificando a evidência ainda pendente e a substituição preparada.

Não edite better-teams/ nem rusty-teams-main/. Não rode testes. Revise o escopo e rode rustfmt --check no arquivo alterado. Informe arquivos, linhas e evidência.
