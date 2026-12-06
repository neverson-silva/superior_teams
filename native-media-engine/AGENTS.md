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

Linux: detectar sessão gráfica e áudio independentemente. Começar pelo perfil prioritário do roadmap; ampliar para KDE/GNOME, Wayland/Xorg e PipeWire/PulseAudio conforme demanda. Não presumir disponibilidade de Portal, GPU, driver ou device. Respeitar consentimento e cancelamento; nunca contornar pickers ou permissões. NVIDIA, AMD e Intel podem utilizar Vulkan conforme suporte; backends de codecs são escolhidos separadamente.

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

## 13. Testes macOS de hot-plug de monitor e câmera

Quando uma tarefa precisar validar desconexão, reconexão, remoção ou recuperação de monitor/câmera no macOS, siga este procedimento antes de abrir uma sessão de captura:

1. Leia `native-media-engine/tools/device-simulator/README.md` e o registro de evidências mais recente em `native-media-engine/tools/device-simulator/evidence/`. Refaça o diagnóstico a cada sessão; nomes, UUIDs, IDs, portas, dependências, versões e capacidades encontrados anteriormente são observações daquele host e podem mudar.
2. Confirme que o CLI está instalado e obtenha o inventário inicial:

   ```sh
   device-simulator doctor --json
   device-simulator list monitors --json
   device-simulator list cameras --json
   device-simulator list usb
   device-simulator list microphones
   device-simulator list speakers
   device-simulator status --json
   ```

   Se o comando não estiver instalado, use `native-media-engine/tools/device-simulator/install.sh`. Registre a saída antes da operação e identifique cada dispositivo por UUID/ID persistente, não apenas por nome.

3. **Monitor externo:** a operação suportada pelo CLI usa BetterDisplay para retirar logicamente o monitor da topologia e CoreGraphics para confirmar a ausência/presença. É adequada para testar consumidores de inventário/eventos de topologia; não representa cabo removido, perda de sinal, renegociação Thunderbolt/EDID ou desligamento físico. Nunca mire no display interno. Antes de cada remoção, confirme que o interno está online e continuará disponível para recuperação. Execute um ciclo reversível e observe a topologia independentemente:

   ```sh
   device-simulator watch monitors --json
   device-simulator cycle monitor <uuid> --count 1 --offline 2 --online 2 --json
   device-simulator status --json
   ```

   Rode `watch` em outro terminal enquanto `cycle` executa; encerre o observador com Ctrl-C depois do retorno. O watcher consulta snapshots em intervalos de aproximadamente um segundo; ele não é uma notificação nativa instantânea. A confirmação do comando usa CoreGraphics; registre separadamente método, tempo até a CLI observar cada estado, evento do watcher e qualquer callback/evento recebido pelo adapter sendo testado. Para validar hot-plug físico, peça ao operador que desconecte/reconecte somente o monitor externo de menor resolução (polegadas não são inferíveis com segurança pelo sistema); mantenha a tela interna e o monitor externo de maior resolução conectados. Não retire o cabo por conta própria. Marque a evidência como física somente após o evento real. Não apresente a operação BetterDisplay como teste físico.

4. **Câmera externa:** primeiro confirme a câmera no inventário AVFoundation e descubra sua ligação/porta na topologia USB. Use corte de energia apenas se `uhubctl` anunciar um hub compatível com chaveamento individual, a câmera estiver associada sem ambiguidade a uma porta controlável e a porta não alimentar tela, armazenamento, rede, teclado ou outro dispositivo essencial. Não use `uhubctl -f`, não force hub desconhecido e não execute `sudo` para contornar ausência de capacidade anunciada. Se não houver suporte comprovado, interrompa a automação: peça/planeje remoção física controlada do cabo pelo operador ou registre como bloqueada. Parar `AVCaptureSession`, liberar a câmera no app ou provocar falha de leitura testa lifecycle/falha de captura; isso **não** é hot-plug.

   Se a remoção física da câmera for necessária, peça ao operador para desconectar/reconectar o cabo USB da câmera externa identificada; não desconecte hubs compartilhados. Depois da remoção real, observe `AVFoundation`/inventário e o stream pela API pública da engine. Confirme a transição para dispositivo indisponível/desconectado, ausência de frames novos, término ou erro esperado do stream, liberação de recursos e reenumeração do mesmo dispositivo após reconectar. Reabra pela API pública e confirme que a captura volta a entregar frames. Inclua falha parcial e stop/reabertura quando fizerem parte do cenário. Não use identificador de webcam ou estado virtual como prova de remoção USB física.

5. Se o CLI persistir um display externo removido e uma execução falhar ou for interrompida, preserve o arquivo de recuperação e execute `device-simulator restore`. Em seguida confirme o UUID em `device-simulator list monitors` e `savedRestoreState: null` em `device-simulator status --json`. O ciclo automático tenta restaurar após SIGINT/SIGTERM; ainda assim, confirme o estado do sistema antes de iniciar outro ciclo. Se a restauração falhar, pare os testes e recupere o monitor antes de continuar.
6. Use sessões físicas opt-in e não transforme prompts de câmera/Screen Recording, mudanças de TCC, SIP ou instalação de extensões em precondições silenciosas. Não desative a tela interna, não desconecte hubs compartilhados ou armazenamento e não deixe execução de ciclo concorrente. Para cada resultado, informe claramente: remoção física ou lógica, fonte que observou a mudança (API nativa, snapshot/polling ou comando), dispositivo/identificador, estados antes/depois, tempo de detecção, se o stream parou, se recursos foram liberados e se a reconexão/recaptura passou.
7. Coloque testes de software em `native-media-engine/tests/`; mantenha o harness CLI e as evidências sob `native-media-engine/tools/device-simulator/`. Atualize a documentação de suporte/limitações diretamente afetada. Não marque uma linha do `docs/media-engine/PLATFORM_CHECKLIST.md` como completa só porque a CLI compilou ou um ciclo lógico passou; o nível de validação deve corresponder ao critério dessa linha.

No host que serviu de referência em 2026-12-04, BetterDisplay + CoreGraphics validaram remoção lógica do display externo, enquanto `uhubctl` não encontrou hub USB compatível e nenhuma desconexão da C920 foi executada. A topologia mudou desde outros testes: o monitor observado foi `S22A33x`, e o Dell U3425WE não estava presente. Esses dados são evidência histórica, não constantes da implementação; execute `doctor` e inventários de novo antes de reutilizar qualquer identificador ou concluir que o hardware permanece igual.

O marco standalone só termina após os gates descritos em `docs/media-engine/MIGRATION_ROADMAP.md`. Mock ou compilação cruzada não fecha gate de hardware nem autoriza integração à chamada Teams. Credenciais de ambientes temporários devem ficar fora do repositório.
