# Native Media Engine — AGENTS.md

## 1. Missão

Construir uma biblioteca multimídia standalone, multiplataforma, Rust-first e native-first para Linux, macOS e Windows.

A engine oferece captura, reprodução, processamento, codecs e renderização de mídia por meio de uma API Rust pública, simples e independente de qualquer aplicação consumidora.

Prioridade: funcionalidade, integração simples, estabilidade e, posteriormente, otimização. Não construir um framework multimídia genérico.

## 2. Princípios obrigatórios

- Functional-first: entregar funcionalidades completas em pequenas fatias utilizáveis.
- Native-first: utilizar APIs nativas do sistema operacional por meio de bindings Rust ou FFI encapsulada.
- Standalone: nenhuma dependência de aplicação, framework de UI, WebView, autenticação, signaling ou RTC.
- Simplicidade: preferir código direto, composição explícita e abstrações pequenas. Não criar camadas, traits, crates ou factories sem necessidade concreta.
- Performance incremental: cópias CPU e conversões são aceitáveis inicialmente; preservar caminhos nativos existentes e otimizar com evidência.
- Capability-driven: selecionar backends conforme disponibilidade e negociação reais, sem implementar todas as alternativas antecipadamente.
- Não remover funcionalidades existentes, adapters ou testes para simplificar o desenvolvimento de uma plataforma.

## 3. Escopo

A engine é responsável por:

- Dispositivos, permissões e capabilities.
- Captura e reprodução de áudio; seleção de dispositivos, mute, volume e medição de nível.
- Captura de câmera, formatos e entrega de frames.
- Captura de monitor, janela e áudio de sistema quando suportado.
- Encoding, decoding e conversões necessárias aos formatos efetivamente consumidos.
- Renderização nativa de frames em superfícies fornecidas pelo host.
- Lifecycle, timestamps, buffers limitados, erros e eventos.

Fora do escopo: RTC, RTP/RTCP, ICE, STUN/TURN, DTLS/SRTP, signaling, transporte de rede, gerenciamento de reuniões, UI de produto e regras de negócio. O consumidor conecta a engine a qualquer biblioteca de transporte externamente. Não criar ports, adapters ou módulos RTC dentro da engine.

## 4. Arquitetura

Preservar a arquitetura hexagonal existente, sem expandi-la desnecessariamente:

```text
media-engine-lab -> media-engine
media-engine -> media-application, media-platform, media-core
media-platform -> media-application, media-core
media-application -> media-core
```

- `media-core`: tipos neutros, formatos, frames, buffers, timestamps, erros, estados e contratos de ownership. Sem SDKs, I/O ou lógica específica de SO.
- `media-application`: services coesos e ports mínimos por capacidade. Coordena lifecycle e operações. Não criar um use case por método.
- `media-platform`: adapters nativos isolados por SO. Possui handles, callbacks, workers e recursos nativos.
- `media-engine`: fachada pública e composition root. Seleciona e injeta adapters explicitamente.
- `media-engine-lab`: CLI/harness independente para exercitar a API pública; diagnóstico visual nativo opt-in quando necessário.

Não criar novas crates ou abstrações apenas para seguir um padrão. Preservar a estrutura real do workspace e adaptar contratos somente quando houver necessidade demonstrada.

## 5. API pública

Manter serviços coesos, como `engine.devices()`, `engine.audio()`, `engine.camera()`, `engine.video()`, `engine.screen_sharing()`, `engine.permissions()` e `engine.diagnostics()`. A renderização pode integrar o serviço de vídeo; não duplicar responsabilidades.

A API deve permitir enumerar, configurar, iniciar, consumir e interromper streams; fornecer frames/áudio a consumidores externos e aceitar mídia externa para reprodução, decoding ou renderização. Expor eventos e erros acionáveis. Definir formatos, timestamps, ownership, limites e threading de cada contrato.

Não exigir janela, runtime assíncrono específico ou framework de UI para utilizar captura e processamento headless. O host fornece a superfície nativa e coordena sua geometria quando renderização for solicitada. Não transportar frames por JSON ou Base64 como contrato padrão.

Manter compatibilidade da API existente quando possível. Exemplos de consumo devem compilar e não depender de um produto específico.

## 6. Backends nativos

| Capacidade | Linux | macOS | Windows 11 |
|---|---|---|---|
| Áudio | PipeWire | CoreAudio / Audio Units | WASAPI |
| Câmera | V4L2 ou PipeWire conforme acesso | AVFoundation | Media Foundation |
| Tela/janela | XDG Desktop Portal + PipeWire | ScreenCaptureKit | Windows Graphics Capture |
| Codecs | VA-API, NVENC/NVDEC ou codec software conforme necessidade e suporte | VideoToolbox | Media Foundation |
| Renderização | EGL/OpenGL ou Vulkan, escolher um caminho inicial funcional | Metal | Direct3D 11 |
| Buffers otimizados | DMA-BUF | CVPixelBuffer / IOSurface | D3D11 Texture |

A tabela define direções, não suporte comprovado nem obrigação de implementar todas as opções. Reutilizar backends existentes funcionais. Não substituir tecnologia já implementada apenas para alinhar a tabela.

Linux: detectar sessão gráfica e áudio independentemente. Os perfis gráficos Linux são KDE e GNOME em Wayland, com PipeWire nativo para áudio e XDG Desktop Portal para tela e janela. Não presumir disponibilidade de Portal, GPU, driver ou device. Respeitar consentimento e cancelamento; nunca contornar pickers ou permissões. NVIDIA, AMD e Intel podem utilizar Vulkan conforme suporte; backends de codecs são escolhidos separadamente.

## 7. Ordem de implementação

- P0 — Foundation: API pública, composição, dispositivos, permissões, erros, lifecycle e exemplo de consumo standalone.
- P1 — Áudio: captura, reprodução, seleção, mute, nível e teste local. AEC, resampling e demais DSP necessários ao uso real, sem reinventar algoritmos.
- P2 — Câmera e vídeo: captura, entrega de frames, preview e consumo de frames externos. Codecs mínimos necessários ao consumidor, sem implementar codecs próprios.
- P3 — Screen sharing: monitor/janela, consentimento, início/parada e áudio de sistema quando suportado.
- P4 — Native rendering: validar uma superfície nativa cedo; completar apresentação de frames externos, resize e lifecycle. O host pode usar outro renderer enquanto este evolui.
- P5 — Expansão e otimização: hotplug avançado, recuperação, mais perfis, aceleração de codecs, GPU-first, zero-copy e benchmarks conforme necessidade.

Segurança de memória, permissões, erros, timestamps e liberação de recursos são obrigatórios desde a primeira fatia. A ordem é orientação padrão; respeitar dependências reais e o PLATFORM_CHECKLIST.md vigente. Não bloquear a entrega de uma capacidade funcional por otimizações ou funcionalidades independentes.

## 8. Regras de execução e memória

- Cada stream possui owner, estado, início/parada explícitos e política de cancelamento. `stop` deve ser idempotente e liberar recursos mesmo após falha parcial.
- Respeitar main thread, COM apartment, filas e afinidade exigidas pelas APIs nativas. Encapsular `unsafe` e documentar invariantes; não declarar `Send`/`Sync` sem segurança demonstrada.
- Filas e pools limitados. Vídeo pode descartar frames antigos para reduzir latência; áudio precisa de política explícita de overflow/underflow.
- Callbacks realtime de áudio não devem bloquear, alocar/desalocar, fazer I/O ou logging. Usar buffers pré-alocados e trabalho limitado.
- Preservar timestamps monotônicos, formatos, stride, canais e sample rate. Não forçar sincronização A/V genérica quando não necessária; preservar dados para que o consumidor possa sincronizar.
- Cópias CPU são aceitáveis no MVP. Preservar recursos nativos quando já disponíveis e seguros. Não afirmar zero-copy sem medir as fronteiras relevantes.
- Usar bindings mantidos; não implementar codecs, scheduler, runtime, framework de grafos, sistema de plugins ou alocador GPU próprio sem necessidade aprovada.

## 9. Isolamento e capabilities

Alterações específicas de SO ficam no adapter, dependências condicionadas por `cfg(target_os)` e testes daquele SO. Mudanças comuns exigem justificativa neutra e atualização dos consumidores afetados. Não alterar outro adapter para fazer o alvo atual funcionar.

Preservar os estados existentes `Unknown`, `Advertised`, `Probed`, `Active` e `Failed`. Enumeração ou compilação não prova execução. Reportar backend efetivo, formato negociado e erro nativo quando disponível. Inventário não deve abrir streams nem solicitar permissões implicitamente.

Não exigir sondagem exaustiva, benchmark ou matriz completa de drivers para cada entrega. Validar as capabilities efetivamente utilizadas pela fatia.

## 10. Testes

Todos os testes ficam exclusivamente em `tests/`, em arquivos separados, registrados no `tests/Cargo.toml` existente:

```text
tests/
  Cargo.toml
  common/
  linux/
  macos/
  windows/
  fixtures/
```

Não criar testes em `src/`, `crates/*/tests/` ou módulos `#[cfg(test)]` no código de produção.

Testar contratos comuns com fakes e fixtures; testar adapters nativos no SO correspondente. Cobrir sucesso, erros relevantes, falha parcial, limites e parada. Testes físicos, pickers e prompts de privacidade são opt-in e separados da suíte padrão. Não alterar permissões, instalar serviços globais ou iniciar daemons para fazer testes passarem.

Executar quando autorizado e disponível:

```sh
cargo fmt --all -- --check
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo run --bin media-engine-lab -- capabilities
git diff --check
```

Manter CI nativo nos três SOs. Não confundir mock, cross-compilation, execução de API e validação física. Respeitar o alvo autorizado na tarefa; não declarar sucesso em plataformas não executadas.

## 11. Processo de desenvolvimento

1. Ler o código existente, AGENTS.md e PLATFORM_CHECKLIST.md aplicável; preservar alterações não relacionadas.
2. Identificar a menor fatia funcional e o adapter responsável. Não pular itens obrigatórios do checklist vigente; registrar bloqueios.
3. Reutilizar código existente. Implementar somente os contratos e dependências necessários à fatia.
4. Expor a funcionalidade pela API pública e validá-la com testes ou exemplo standalone.
5. Executar verificações disponíveis, revisar o diff e atualizar somente documentação afetada.
6. Reportar o que funciona, comandos executados, limitações, testes pendentes e próximo passo.

Manter instruções permanentes neste arquivo; prioridades temporárias, perfis ativos e restrições de execução pertencem à tarefa ou roadmap. Documentação arquitetural e exemplos devem acompanhar a engine e não depender de caminhos externos ao workspace para seu uso standalone. Preservar documentos existentes até que sejam migrados explicitamente.

## 12. Critério de conclusão

Uma fatia está implementada quando possui API consumível, backend real ou limitação explícita, lifecycle seguro, erros acionáveis, testes proporcionais e exemplo de uso quando necessário. Só declarar suporte nativo validado após execução no ambiente correspondente.

Não exigir integração com qualquer produto para concluir a engine. Não exigir a conclusão de toda a engine para que um consumidor utilize capacidades já implementadas.

**Entregar primeiro. Estabilizar depois. Otimizar com evidência.**

## 13. Validação manual de hot-plug no macOS

Quando for necessário validar desconexão e reconexão físicas, o operador deve executar a ação no dispositivo; não use script, CLI ou automação para simular ou controlar a remoção.

- **Monitor externo:** confirme que a tela interna está ativa e que continuará disponível. Peça ao operador para desconectar e reconectar somente o monitor externo de menor resolução, mantendo ligados a tela interna e o monitor externo de maior resolução. Nunca desconecte a tela interna. Registre o dispositivo e o identificador observados antes e depois, o evento de remoção, o comportamento do stream, a liberação dos recursos e a recuperação após reconexão.
- **Câmera externa:** peça ao operador para desconectar e reconectar o cabo USB da câmera identificada. Não remova hubs compartilhados nem outros dispositivos. Observe a enumeração AVFoundation e o stream pela API pública: dispositivo indisponível/desconectado, ausência de novos frames, erro ou término esperado, liberação de recursos, reenumeração e entrega de frames após reabrir a captura.
- Use testes físicos opt-in. Não altere permissões TCC, SIP ou extensões do sistema sem solicitação explícita. Parar uma captura ou provocar erro de leitura testa lifecycle/falha do stream; não classifique isso como hot-plug físico.
- Registre se a remoção foi física, qual dispositivo/identificador foi afetado, estados antes/depois, tempo observado até a detecção, se o stream parou, se os recursos foram liberados e se a captura voltou após reconectar. Só marque o critério correspondente em `docs/media-engine/PLATFORM_CHECKLIST.md` como concluído quando a evidência cumprir o nível de validação pedido.

O marco standalone só termina após os gates descritos em `docs/media-engine/MIGRATION_ROADMAP.md`. Mock ou compilação cruzada não fecha gate de hardware nem autoriza integração à chamada Teams. Credenciais de ambientes temporários devem ficar fora do repositório.
