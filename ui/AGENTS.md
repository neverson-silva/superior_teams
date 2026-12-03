# Instruções do projeto

Estas regras se aplicam ao SuperiorTeams em todo o repositório. Preserve o comportamento existente e faça mudanças focadas na solicitação atual.

## Interface e arquitetura

- Use Tailwind CSS primeiro e reutilize componentes e tokens existentes. Evite CSS global, estilos inline para valores estáticos e componentes duplicados.
- Para qualquer ícone de interface, priorize os Fluent System Icons da Microsoft do pacote oficial [`@fluentui/react-icons`](https://www.npmjs.com/package/@fluentui/react-icons). Reutilize as variantes e os tamanhos oficiais sempre que houver um equivalente adequado, inclusive no lugar de caminhos SVG copiados. Nunca instale, importe ou use `lucide-react`.
- Mantenha a hierarquia semântica, acessibilidade por teclado e cursor `pointer` em controles acionáveis.
- Respeite a arquitetura existente de cada área. Antes de alterar fluxos de chat, calendário, autenticação ou reuniões, localize os componentes, stores, serviços e comandos nativos que participam do fluxo.
- Evite mudanças de layout que desestabilizem virtualização, paginação, medidas de mensagens, âncora de scroll ou redimensionamento do composer.

## Internacionalização

- Toda interface deve suportar português brasileiro (`pt-BR`), espanhol (`es`), inglês americano (`en-US`) e francês (`fr`). Não escreva texto de interface diretamente em componentes.
- Use FormatJS (`react-intl`) como única fonte de mensagens de interface. Mantenha os catálogos centralizados e tipados em `src/i18n/messages.ts`; não crie arquivos `*-copy.ts`, mapas de tradução por componente/domínio nem cópias paralelas.
- Em cada componente ou hook React que exiba texto localizado, use `const { t } = useLocale()` e chaves completas e estáveis, por exemplo `t("calendar.dialog.cancel")`. Não selecione o idioma no componente, não passe locale para funções de cópia e não use `t` para retornar um catálogo/namespace inteiro.
- `useLocale()` é a API React única para idioma ativo, tradução e formatação localizada. Use `t` para mensagens e as funções do hook para datas, horários, números e valores relativos. Não acesse `useLocaleStore` apenas para traduzir ou formatar texto.
- Fora de React, use os adaptadores compartilhados de `src/i18n`, alimentados pelos mesmos catálogos FormatJS. Não importe hooks React nem replique mensagens, regras de pluralização ou formatação.
- Agrupe IDs por domínio e componente. Use argumentos ICU (`{name}`), plural (`{count, plural, ...}`) e select quando a frase variar com dados; não monte frases traduzidas concatenando fragmentos.
- Preserve conteúdo do usuário e dados recebidos do Teams, como mensagens, nomes, títulos, URLs e nomes de canais. Não traduza esses valores.
- Não envie a preferência de idioma a serviços externos nem acrescente cabeçalhos, parâmetros, campos ou escopos de API sem evidência explícita do contrato.
- Erros exibidos ao usuário devem usar códigos estáveis e cópia localizada; mantenha detalhes originais, códigos HTTP, request IDs e escopos disponíveis para diagnóstico.

## Desempenho e mídia

- Trate GPU-first e baixo consumo de memória como objetivos de implementação. Prefira aceleração de hardware quando disponível, limite buffers e cópias, e mantenha fallback funcional quando o dispositivo ou driver não oferecer suporte.
- Não declare suporte real a um sistema operacional, backend de mídia ou captura de tela sem distinguir o que foi compilado do que foi executado e validado nesse ambiente.
- Para câmera, áudio, efeitos, reuniões e compartilhamento, preserve inicialização rápida, liberação correta de recursos e comportamento claro quando permissões ou serviços do sistema não estiverem disponíveis.

### Chamadas e reuniões pela rede

- Use a Native Media Engine do projeto para captura de microfone, câmera e tela, processamento, codecs e reprodução. Integre a engine ao backend Rust do Tauri pela fachada `MediaEngine::for_host()`. Mantenha frames, PCM e superfícies no lado nativo e exponha comandos, estado e eventos à UI. [Checklist da engine](../docs/media-engine/PLATFORM_CHECKLIST_V2.md#chamadas-pela-rede-e-consumo-da-api)
- Use o crate externo `rtc`, escrito em Rust, como implementação WebRTC para chamadas e reuniões. Mantenha a dependência no backend Tauri ou em um adapter pertencente ao aplicativo. Delegue ao crate os protocolos WebRTC, como ICE, DTLS e RTP/RTCP. [Documentação do crate rtc](https://docs.rs/rtc/latest/rtc/)
- Conecte o `rtc` Sans-I/O aos sockets, ao loop de eventos e aos timers do host. O aplicativo fornece a sinalização, gerencia a sessão de chamada ou reunião e liga a mídia da engine às tracks do RTC. Valide a interoperabilidade nos fluxos reais do aplicativo. O aceite standalone da engine é feito no laboratório próprio por OS ou perfil. [Sinalização e loop de eventos de rtc](https://docs.rs/rtc/latest/rtc/#core-api-methods)

## APIs e engenharia reversa

- Não invente endpoints, permissões, escopos, parâmetros ou comportamento de serviços. Confirme contratos no código e nas fontes disponíveis antes de alterar chamadas externas.
- Quando uma dúvida depender do cliente nativo Microsoft Teams, faça engenharia reversa com REA e Ghidra. Prefira análise estática do binário e recursos empacotados; use observação em runtime somente quando necessária e autorizada.
- Não use Hopper. Uma string ou símbolo isolado no binário não comprova que uma API, cabeçalho ou fluxo esteja ativo; registre evidência, método e nível de confiança.
- Use `better-teams` e `rusty-teams-main` como referências auxiliares, sem presumir que representam o comportamento do cliente oficial.

## Inicialização, janelas e persistência

- Não bloqueie splash ou abertura de janela por operações assíncronas sem limite. Preserve inicialização resiliente e estados de erro recuperáveis.
- Considere todas as janelas Tauri que carregam a interface: principal, splash, autenticação, pré-ingresso e reunião. Preferências compartilhadas devem persistir e sincronizar entre janelas sem exigir reinício.
- Preserve isolamento de dados por conta, cache local, sincronização e contratos entre frontend e comandos Rust. Não exiba cache de uma conta antes de confirmar a identidade correspondente.

## Validação e mudanças

- Antes de editar, confira o estado do repositório e leia as instruções locais aplicáveis. Preserve alterações preexistentes do usuário.
- Faça a validação mais específica disponível para a área modificada. O build do frontend é `npm run build`; verificações de tema disponíveis incluem `npm run check:theme` e `npm run audit:design-system`; comandos Rust devem ser executados em `src-tauri`.
- Não adicione nem execute testes sem solicitação explícita de teste. Se a validação pedida não puder ser feita no sistema operacional ou dispositivo disponível, informe essa limitação em vez de afirmar que foi validada.
- Revise `git diff` e `git diff --check`; não reverta alterações preexistentes do usuário nem reformate arquivos sem relação com a tarefa.
- Ao concluir, resuma o que mudou, por que, quais verificações foram executadas e quaisquer limites de validação relevantes.



ESSE EH UM LINUX TEMPORARIO

senha: never123