# Seleção de backends em runtime

## Objetivo

Selecionar uma combinação por recurso e por sessão: câmera, captura de tela, entrada/saída de áudio, captura de áudio do sistema, GPU/compositor, encoder, decoder e processador de áudio. Não existe um único “backend da plataforma” que responda a todas essas perguntas.

## Descoberta e seleção

1. **Inventariar contexto:** OS, versão, arquitetura, sessão gráfica, compositor, GPU, driver, dispositivo, formatos, permissões e serviços da sessão.
2. **Filtrar hard requirements:** API suportada pelo SO/driver, formato/pixel format negociável, codec/profile requerido, permissão e capacidade para importar/exportar o recurso.
3. **Provar capacidade:** abrir a sessão e fazer um probe de baixo impacto apropriado (stream/device/session); uma lista estática não vira estado ativo.
4. **Montar caminhos compatíveis:** verificar import, fences, cor, bit depth, timestamp e device identity entre captura → efeito → compositor/codec.
5. **Pontuar candidatos restantes:** estabilidade observada, latência, energia, GPU/CPU, cópias, qualidade e custo de manutenção. Prioridades são políticas explícitas por uso, não números inventados.
6. **Ativar e reportar:** registrar backend, modo acelerado, prova que passou, alternativas e motivo de rejeição.
7. **Recuperar falha:** um erro de device/GPU/permissão provoca fallback anunciado e limitado; evitar alternância infinita de backend.

## Tipos de evidência

- `Unknown`: ainda não consultado.
- `Advertised`: OS/driver anuncia API ou codec.
- `Probed`: probe curto criou sessão/abriu stream com parâmetros básicos.
- `Active`: recurso sendo usado no caminho real.
- `Failed`: tentativa falhou, incluindo código, estágio e timestamp.

O relatório precisa separar “compilado”, “advertised”, “probed” e “active”. Para encode/decode acelerados, confirmar via API a sessão efetiva; para compartilhamento GPU, provar que a superfície foi importada sem readback; para áudio, confirmar endpoint/stream que realmente está ativo.

## Política de pontuação

Hard constraints eliminam candidatos incompatíveis. Entre candidatos viáveis, a política considera:

1. Qualidade/compatibilidade do formato e codec exigido.
2. Estabilidade conhecida e suporte do driver.
3. Latência/energia medida para o perfil de uso.
4. Custo de transferência de memória e readbacks.
5. Disponibilidade de fallback funcional.

“Mais GPU” não é sempre melhor: resolução pequena, driver com bug, import cross-device caro ou custo de wakeup podem fazer a rota CPU/SIMD ganhar. A escolha precisa guardar motivo e permitir override diagnóstico restrito para depuração.

## Compatibilidade de pipeline

O selector produz um grafo, não quatro decisões independentes. Por exemplo, um frame DMA-BUF pode ser capturado com zero CPU copy, mas se o encoder escolhido só aceita pixels CPU, o grafo inteiro terá readback. O planner deve rejeitar ou pontuar a combinação como um todo:

`capture format/storage → GPU import → effects → encoder input → decoder output → compositor → present`

Colorimetria, stride, planes, HDR/P010, timestamp, sincronização e device identity fazem parte da compatibilidade.

## Regras específicas do Linux

- Detectar sessão, desktop e portal, mas usar variáveis apenas como pistas. Portal é uma interface DBus, possui configuração de backend por desktop e pode retornar cancelamento, denegação, stream/FD ou falha.
- Wayland precisa consentimento via portal quando captura for mediada pelo compositor; não contornar essa fronteira de segurança.
- XWayland é tratado como Wayland para captura; o X server de compatibilidade não habilita fallback direto. Em X11 nativo, Portal é preferido; Composite + MIT-SHM, Composite com readback CPU e root-image readback são candidatos somente quando probes confirmam que Portal não está disponível antes de consentimento. Cancelamento, negação, revogação ou falha depois de iniciar Portal nunca mudam silenciosamente para captura direta.
- O selector atual de rotas é uma política de candidatos: extensão anunciada não prova stream nem frame. A rota X11 registra obrigatoriamente readback CPU. O adapter Portal registra o tipo de cada bloco `spa_data` de buffers recebidos (incluindo `DmaBuf`) sem mapear nem importar os pixels; isso não comprova modifier, fences nem compatibilidade GPU. Somente um primeiro frame recebido pode aparecer como `Active`.
- Distinguir PipeWire nativo, servidor PipeWire com compatibilidade Pulse, daemon PulseAudio, ALSA direto e JACK. Uma conexão Pulse pode estar atendida pelo `pipewire-pulse`.
- V4L2: abrir só nodes de captura, diferenciar permissão/ocupação/desconexão, exigir streaming single-planar no adapter atual e negociar formatos raw suportados. O caminho MMAP copia cada frame aceito para armazenamento CPU próprio e expõe bytes copiados; não marcar como GPU/DMA-BUF ativo. O node pode mudar entre inventário e abertura, então erro de `ENOENT`/`ENODEV` encerra a tentativa com estado de desconexão.
- DMA-BUF só é capability ativa após negociação de formato/modifier e sincronização acquire/release com a API importadora. Não fazer `mmap` indiscriminado.
- Não fixar NVENC/VA-API pelo fabricante da GPU; inicializar e confirmar codec/perfil. Manter fallback software e publicar sua ativação.

## Recuperação

- Falha de permissão: não tentar contornar; expor estado e instrução para reautorizar.
- Interrupção de uma stream PipeWire que já ficou ativa: recriar uma sessão Portal uma única vez, preservando consentimento mediado pelo sistema; erros de negociação inicial, cancelamento ou ausência de frames não repetem o picker automaticamente. Registrar a tentativa e encerrar com o erro original se a sessão renovada também falhar.
- Remoção de dispositivo: cancelar stream, liberar referências e escolher alternativa compatível sem reutilizar handle inválido.
- Falha de codec/GPU: tentar backend alternativo somente se o formato já negociado permitir; senão renegociar por contrato ou encerrar com diagnóstico claro.
- Perda de superfície: reconstruir contexto/texture e reimportar frames; frames atrasados podem ser descartados com contador, sem bloquear áudio.
- Fallback mantém mesma telemetria para comparar caminhos.

## Diagnóstico por escolha

Cada linha de relatório deve mostrar `resource`, `candidate`, `evidence`, `status`, `reason`, `fallback`, `active format`, `copy/readback counts`, `latency sample`, e a versão de OS/driver usada. Nenhum valor de hardware deve ser deduzido apenas de nome do device.
