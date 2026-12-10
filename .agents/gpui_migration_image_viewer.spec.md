Implementar o item 3 da migração Qt→GPUI: animação de expansão do visualizador de imagem desde a miniatura, dimensões decodificadas quando metadados faltarem, hit testing correspondente e retry visual compatível.

Escopo permitido: apenas crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs, message_content_view.rs, message_image_tile.rs e crates/superior_gpui/src/ui/app/root/chat.rs. Não edite outros arquivos.

Referência Qt: crates/superior_qt/ui/qml/chat/MessageImageTile.qml:110-125 captura o retângulo da miniatura e abre; linhas 243-250 usam dimensões de metadados, dimensões carregadas e fallback; linhas 275-312 animam o quadro da imagem; linhas 435-478 navegam, repetem carregamento após 80ms, animam 230ms OutCubic de entrada e 200ms InCubic de saída. O GPUI já tem o visualizador e anima tamanho do painel em message_attachment_preview_dialog.rs:1938-1964. Preserve ações atuais e requests/backend.

Passe o retângulo de origem pela intenção existente a partir do elemento GPUI clicado. Use limites/posições da árvore GPUI e animação GPUI para interpolar x/y/largura/altura do quadro da imagem, preservando layout final dos controles. Para dimensões ausentes, obter medidas do RenderImage/cache GPUI após decode se a versão 0.2.2 expuser caminho estável. Reproduza a ordem de fallback do QML e o comportamento de Retry existente. Se GPUI não expuser geometria transformável/hit test confiável, implemente o melhor fallback no pipeline GPUI e deixe comentário TODO específico, sem adicionar Qt, WebView ou native-media-engine.

Sem backend, sem nova funcionalidade, sem corrigir outros bugs. Não edite better-teams/ nem rusty-teams-main/. Não rode testes. Revise o escopo e rode rustfmt --check nos arquivos alterados. Informe arquivos, linhas e limites verificados.
