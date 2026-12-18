# Instruções para agentes — Superior Teams

Estas instruções se aplicam a todo o repositório. Leia também os arquivos `AGENTS.md` dos diretórios em que trabalhar; eles complementam estas regras com requisitos locais.

## Regra obrigatória: proteção de vendor

**Nunca edite arquivos dentro de `vendor/`.** Não crie, remova, renomeie, reformate nem aplique patches nesse diretório. Configure comandos de busca, geração, formatação e correção automática para respeitar esse limite.

## Estrutura do projeto

- `crates/desktop`: aplicativo desktop principal, incluindo interface nativa, casos de uso, persistência e integrações com Teams e Microsoft Graph.
- `crates/native-media-engine`: captura, reprodução, transporte e adaptadores de mídia das plataformas.
- `crates/native-media-effects`: processamento e efeitos de áudio e vídeo.
- `crates/fluent-ui`: componentes e recursos visuais compartilhados.
- `docs/`: documentação técnica, decisões, auditorias e evidências de validação.

Use `README.md`, os manifests dos crates e a documentação da implementação ativa para identificar os comandos e contratos atuais. Não presuma que a raiz é um workspace Cargo. A identidade do aplicativo é **Superior Teams Desktop**, e seu caminho é `crates/desktop`.

## Fluxo de trabalho

- Antes de editar, confira `git status --short`, leia as instruções aplicáveis e acompanhe o fluxo afetado até seus consumidores e dependências.
- Preserve alterações preexistentes, inclusive arquivos não rastreados. Não use comandos destrutivos para limpar o ambiente ou simplificar a tarefa.
- Faça mudanças coerentes com o objetivo solicitado. Corrija causas, mantenha interfaces consistentes e evite refatorações laterais sem necessidade.
- Atualize caminhos, comandos, documentação e consumidores quando alterar nomes, contratos ou organização de módulos.
- Use `rg` e buscas delimitadas. Exclua artefatos de build e diretórios sem relação com a tarefa.
- Avance autonomamente nas ações autorizadas. Peça esclarecimento quando faltar uma decisão que altere o comportamento esperado ou o escopo.

## Arquitetura e implementação

- Mantenha regras de domínio em `domain`, coordenação de casos de uso em `application` e acesso a serviços, sistema operacional e persistência em `infrastructure`.
- A interface apresenta estado e emite intenções. Não coloque rede, consultas ao banco ou regras de negócio em métodos de renderização.
- Integre mídia pelas portas e adaptadores dos crates nativos. Uma configuração apresentada como funcional deve controlar o processamento ou roteamento correspondente.
- Respeite as versões resolvidas nos manifests e lockfiles. Não adicione dependências ou atualize versões sem necessidade para a tarefa.
- Evite abstrações sem uso concreto, duplicação de estado e arquivos que acumulem responsabilidades independentes.
- Exponha recursos indisponíveis com estado e explicação claros. Não apresente simulações, valores fixos ou operações vazias como integração concluída.

## Concorrência, desempenho e ciclo de vida

- Mantenha a thread de interface livre de I/O, espera e processamento pesado. Execute essas operações em tarefas assíncronas ou workers apropriados.
- Defina quem possui cada tarefa, stream, inscrição e recurso nativo, e quando eles são encerrados.
- Cancele ou invalide respostas antigas ao trocar de conta, conversa, janela ou sessão de chamada.
- Limite filas, caches, buffers e concorrência. Preserve paginação, virtualização e carregamento incremental de listas extensas.
- Evite cópias desnecessárias de mídia e atualizações globais de interface para alterações locais.

## Dados e integrações

- Não invente endpoints, permissões, scopes, parâmetros ou comportamentos de serviços. Confirme contratos antes de implementá-los e registre incertezas relevantes.
- Preserve isolamento de dados, cache e estado por conta. Valide a identidade e a geração da sessão antes de publicar resultados assíncronos.
- Armazene credenciais no mecanismo seguro do sistema operacional. Não grave tokens, senhas ou conteúdo sensível em logs, fixtures ou documentação.
- Trate falhas de rede, autorização, persistência e dispositivos de forma explícita. Não descarte erros que afetem o resultado apresentado ao usuário.
- Preserve compatibilidade dos dados persistidos e planeje migração quando alterar formatos ou chaves.

## Interface e idiomas

- Reutilize componentes e tokens semânticos de tema. Preserve consistência visual, foco, navegação por teclado e estados de carregamento, vazio e erro.
- Centralize textos de interface nos catálogos de tradução e mantenha `pt-BR`, `es`, `en-US` e `fr` consistentes.
- Preserve o conteúdo original fornecido por usuários e serviços. Use parâmetros e pluralização para textos variáveis.
- Mantenha detalhes internos de implementação fora dos fluxos do produto, exceto quando forem necessários para uma decisão do usuário.

## Validação e entrega

- Siga a política de testes do diretório afetado e as instruções explícitas da tarefa. Não amplie a execução para testes de hardware, chamadas reais ou fluxos interativos sem considerar o escopo autorizado.
- Para mudanças Rust no desktop, execute a partir da raiz, quando aplicável:

  ```sh
  cargo fmt --manifest-path crates/desktop/Cargo.toml --check
  cargo check --manifest-path crates/desktop/Cargo.toml
  ```

- Para outros crates, use o manifest e as verificações correspondentes. Não reformate arquivos sem relação com a alteração para fazer uma verificação passar.
- Revise o diff e execute `git diff --check`. Confirme que nenhum arquivo em `vendor/` foi alterado.
- Diferencie compilação, testes automatizados e execução real. Não declare suporte a plataforma, dispositivo ou integração com base apenas em compilação.
- Na entrega, informe o comportamento alterado, a validação executada e as limitações observadas. Descreva bloqueios com evidências e não declare concluído o que permanece sem implementação ou validação.
