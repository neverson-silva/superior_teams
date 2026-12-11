# Instruções do Superior Teams GPUI

Estas instruções se aplicam ao crate em `crates/superior_gpui`. As instruções da raiz também se aplicam.

## Arquitetura

- Consulte `docs/architecture.md` para os objetivos e critérios da implementação GPUI. Para multimídia, use `crates/native-media-engine` e sua arquitetura hexagonal como referência de portas e adaptadores.
- `superior_qt` e `superior_tauri` são implementações independentes e não são base para decisões de arquitetura, comportamento, contratos ou interface do GPUI. Não copie código, fluxos, manifests ou decisões desses projetos.
- Preserve os limites deste crate: `domain` contém tipos e regras de domínio, `application` contém casos de uso e coordenação, `infrastructure` contém rede e persistência. A UI GPUI apresenta estado e envia intenções aos casos de uso; não concentre regra de negócio, acesso a serviços ou SQL em `Render`.
- Integre bibliotecas por adaptadores locais e portas com ciclo de vida explícito. Não crie dependência de caminho para checkouts externos, exceto crates locais autorizados pelo próprio repositório, como `native-media-engine`.
- Não introduza Tauri, WebView, Chromium, React ou TypeScript neste crate.

## Implementação com GPUI

- Confira a versão de GPUI fixada no `Cargo.toml` e no `Cargo.lock` antes de usar uma API. Prefira documentação e exemplos compatíveis com a versão resolvida.
- Modele telas como views GPUI e componha a interface com elementos e estilos suportados pela versão do crate. Use estado, eventos, ações, foco, inscrições e atualização de entidades do GPUI. Não presuma compatibilidade com CSS, Tailwind ou DOM.
- Mantenha `render` determinístico e rápido: não faça I/O, espera, parsing pesado, conversão de mídia ou trabalho de rede durante renderização ou despacho de eventos da UI.
- Execute rede, banco de dados, autenticação, captura, codificação e decodificação em tarefas assíncronas ou workers apropriados. Publique resultados de volta pelo mecanismo de atualização de estado do GPUI, respeitando thread de UI, cancelamento e ciclo de vida de janela, conta e aplicação.
- Evite estado global mutável e tarefas sem dono claro. Cancele ou invalide trabalho quando a conta sair, a janela fechar ou a reunião terminar.

## Interface, temas e idiomas

- Siga os requisitos de interface definidos para o GPUI e preserve os fluxos próprios deste crate. Não use outra implementação como fonte de verdade.
- Centralize tokens semânticos de cor, tipografia, espaçamento, dimensões e estados interativos em um tema GPUI. Evite cores e medidas duplicadas em componentes.
- Suporte `pt-BR`, `es`, `en-US` e `fr`. Mantenha mensagens em um catálogo central; não escreva texto de interface diretamente nas views nem crie cópias de catálogo por tela. Use argumentos e regras de pluralização para texto variável.
- Preserve sem tradução o conteúdo fornecido por usuários e serviços, como mensagens, nomes, títulos, URLs e nomes de canais. Localize erros na apresentação usando códigos estáveis e mantenha detalhes técnicos originais para diagnóstico.
- Para ícones, prefira Fluent System Icons e preserve avisos de licença. Não introduza `lucide` nem copie SVGs sem rastrear origem e licença.

## Dados, autenticação e integrações

- Antes de alterar um fluxo, siga a implementação GPUI de ponta a ponta: view, método do backend, caso de uso, adaptador e persistência.
- Não invente endpoints, permissões, scopes, cabeçalhos, parâmetros ou comportamento de serviços. Confirme contratos nas fontes oficiais do serviço e na implementação ativa deste crate.
- Preserve isolamento de cache e banco por conta. Nunca mostre dados locais de outra conta enquanto a identidade atual não estiver confirmada. Armazene refresh tokens no credential store do sistema operacional e mantenha tokens de acesso apenas em memória.

## Desempenho, mídia e ciclo de vida

- Trate renderização acelerada por GPU, baixo consumo de CPU e memória e resposta rápida da UI como objetivos. Preserve paginação, virtualização ou carregamento incremental para listas longas.
- Limite caches, filas, concorrência, buffers e decodificações. Evite cópias grandes entre tarefas e a UI; mantenha frames e buffers de mídia fora da árvore de elementos sempre que a integração permitir.
- Distinga dependência compilada de execução validada. Não declare suporte a sistema operacional, backend gráfico, captura ou codec sem indicar o ambiente e a validação observada.

## Mudanças e validação

- Antes de editar, verifique o estado do repositório e leia as instruções locais aplicáveis. Preserve alterações preexistentes e mantenha a mudança dentro do crate GPUI, salvo pedido explícito por outro escopo.
- Não adicione nem execute testes sem solicitação explícita. Para mudanças Rust, use verificações específicas disponíveis no crate, como `cargo fmt --check` ou `cargo check`.
- Revise o diff e `git diff --check`. Não reverta alterações preexistentes nem reformate arquivos sem relação com o pedido.
- Ao concluir, informe o que mudou, quais verificações foram executadas e qualquer limite de validação relevante.
