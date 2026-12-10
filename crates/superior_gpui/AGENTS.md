# Instruções do Superior Teams GPUI

Estas instruções se aplicam ao crate em `crates/superior_gpui`. As instruções do `AGENTS.md` da raiz também se aplicam.

## Base do produto e arquitetura

- Consulte a [arquitetura do Superior Teams GPUI](docs/architecture.md) antes de implementar ou alterar a interface, os fluxos de multimídia, a integração com o sistema operacional ou a ordem de migração. O documento descreve as escolhas técnicas e os critérios de aceite por plataforma.
- Use `crates/superior_qt/ui` como referência principal de comportamento, fluxos, contratos e experiência do Superior Teams. Consulte também `crates/superior_qt/docs` quando precisar entender decisões, lacunas ou validações já feitas.
- A implementação alvo é Rust com GPUI. A versão Qt é a base funcional do produto, não uma dependência da interface: adapte a apresentação QML e a integração CXX-Qt para GPUI sem carregar conceitos de widgets Qt para a nova UI.
- Não use a versão Tauri/React como fonte de verdade para arquitetura ou comportamento. Não introduza Tauri, WebView, Chromium, React, TypeScript ou uma camada web neste crate.
- Preserve os limites já usados pela aplicação Qt: `domain` para tipos e regras de domínio, `application` para casos de uso e coordenação, `infrastructure` para rede e persistência. A UI GPUI apresenta estado e envia intenções aos casos de uso; não concentre regra de negócio, acesso a serviços ou SQL em `Render`.
- Reaproveite ou adapte código Rust do Qt quando isso mantiver contratos e reduzir duplicação. Antes de extrair módulos, confira dependências, propriedade dos dados e ciclo de vida; não crie dependência de caminho para checkouts externos.
- A raiz do repositório proíbe editar qualquer arquivo em `better-teams/` ou `rusty-teams-main`. Essa restrição é absoluta; não altere esses diretórios.

## Implementação com GPUI

- Confira a versão de GPUI fixada no `Cargo.toml` e no `Cargo.lock` deste crate antes de usar uma API. GPUI evolui junto com o ecossistema Zed; prefira exemplos e documentação compatíveis com a versão resolvida, começando por [GPUI Examples](https://gpui.rs/examples/), em vez de presumir que exemplos antigos continuam válidos.
- Modele telas como views GPUI e componha a interface com elementos e estilos suportados pela versão do crate. Use os mecanismos GPUI de estado, eventos, ações, foco, inscrições e atualização de entidades. Não presuma compatibilidade completa com CSS, Tailwind, DOM ou componentes nativos de Qt.
- Mantenha `render` determinístico e rápido: não faça I/O, espera, parsing pesado, conversão de mídia ou trabalho de rede durante renderização ou despacho de eventos da UI.
- Execute rede, banco de dados, autenticação e decodificação em tarefas assíncronas ou workers apropriados. Publique resultados de volta pelo mecanismo de atualização de estado do GPUI, respeitando thread de UI, cancelamento e ciclo de vida de janela, conta e aplicação.
- Evite estado global mutável e inscrições/tarefas sem dono claro. Cancele ou invalide trabalho quando a conta sair, a janela fechar ou a conversa selecionada mudar, conforme o contrato do fluxo.
- Prefira estado tipado e eventos de domínio a JSON ou strings como protocolo interno da UI. Preserve formatos externos somente quando forem parte de um contrato existente.
- Faça os controles acessíveis: nome e papel semântico, foco visível, navegação por teclado, ordem de tabulação e estados legíveis por tecnologia assistiva. Para atalhos, use as ações e bindings do GPUI disponíveis na versão fixada.

## Interface, temas e idiomas

- Use a versão Qt para conferir hierarquia, espaçamento, densidade e estados das telas. Preserve os fluxos existentes de autenticação, inicialização, chat, calendário, equipes, busca, chamadas e reuniões ao migrá-los.
- Centralize tokens semânticos de cor, tipografia, espaçamento, dimensões e estados interativos em um tema GPUI. Use `crates/superior_qt/ui/qml/Theme.qml` como referência dos tokens e variantes existentes: escuro, claro, clássico, alto contraste e automático/sistema. Evite cores e medidas duplicadas em componentes.
- Toda a interface deve suportar `pt-BR`, `es`, `en-US` e `fr`, como a versão Qt. Mantenha mensagens em um catálogo central; não escreva texto de interface diretamente nas views nem crie cópias de catálogo por tela. Use argumentos e regras de pluralização para texto variável.
- Preserve sem tradução o conteúdo fornecido por usuários e serviços, como mensagens, nomes, títulos, URLs e nomes de canais. Localize erros na apresentação usando códigos estáveis e mantenha detalhes técnicos originais para diagnóstico.
- Para ícones, prefira Fluent System Icons e reutilize os assets licenciados já disponíveis na versão Qt quando apropriado. Preserve os avisos de licença. Não introduza `lucide` nem copie SVGs sem rastrear origem e licença.

## Dados, autenticação e integrações

- Antes de alterar um fluxo, siga-o de ponta a ponta na versão Qt: view QML, método exposto pelo backend, caso de uso, adaptador remoto/local e persistência. Consulte os arquivos correspondentes em `crates/superior_qt/ui/src/{domain,application,infrastructure}`.
- Não invente endpoints, permissões, scopes, cabeçalhos, parâmetros ou comportamento de serviços. Confirme contratos no código Qt e nas fontes documentadas antes de mudar uma integração.
- Preserve isolamento de cache e banco por conta. Nunca mostre dados locais de outra conta enquanto a identidade atual não estiver confirmada. Armazene refresh tokens no credential store do sistema operacional e mantenha tokens de acesso apenas em memória, conforme o fluxo Qt.
- Mantenha cache local útil quando a rede falhar e apresente estados recuperáveis. Operações de startup, sincronização, logout e reconexão devem ter limites de tempo, cancelamento e tratamento explícito de erro; não bloqueie a abertura da janela esperando indefinidamente por serviços remotos.
- Leia o código ativo e os manifests Qt antes de substituir uma biblioteca. Se código e documentos de arquitetura divergirem, registre a divergência e confirme a implementação atualmente usada antes de decidir uma migração.

## Desempenho, mídia e ciclo de vida

- Trate renderização acelerada por GPU, baixo consumo de CPU e memória, e resposta rápida da UI como objetivos. Para listas longas de conversas, mensagens, eventos e participantes, preserve paginação, virtualização ou carregamento incremental e a posição de scroll.
- Limite caches, filas, concorrência, buffers e decodificações. Evite cópias grandes entre tarefas e a UI; mantenha frames e buffers de mídia fora da árvore de elementos sempre que a integração permitir.
- Antes de alterar áudio, câmera, tela, codecs ou reuniões, inspecione os fluxos ativos em `crates/superior_qt/ui/src/application/meeting_call.rs`, `crates/superior_qt/ui/src/infrastructure/remote/meeting_rtc.rs` e nos crates de `crates/native-media-engine`. Preserve a integração existente ou documente a razão técnica para substituí-la.
- Distinga dependência compilada de execução validada. Não declare suporte a sistema operacional, backend gráfico, captura ou codec sem indicar o ambiente e a validação observada.

## Mudanças e validação

- Antes de editar, verifique o estado do repositório e leia instruções locais aplicáveis. Preserve alterações preexistentes; mantenha a mudança dentro do crate GPUI, salvo se o pedido exigir explicitamente outro escopo.
- Não adicione nem execute testes sem solicitação explícita. Para mudanças Rust, use a verificação específica disponível no crate, por exemplo `cargo fmt --check` ou `cargo check`, sem afirmar validação que não foi executada.
- Revise o diff e `git diff --check`. Não reverta alterações preexistentes nem reformate arquivos sem relação com o pedido.
- Ao concluir, informe o que mudou, quais verificações foram executadas e qualquer limite de validação relevante.

PROIBIDO USAR NATIVE MEDIA ENGINE (crate local)
