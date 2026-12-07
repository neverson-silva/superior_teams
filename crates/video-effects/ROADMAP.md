# SuperiorTeams Video Effects — Roadmap

Este roadmap é sequencial. **Não pular itens nem marcar trabalho parcialmente validado como concluído.** Linux e Windows ficam documentados como alvos futuros; a implementação nativa desta fase é macOS. A engine de efeitos permanece standalone.

Cada item deve ser concluído e evidenciado antes de iniciar o próximo item dependente. Quando uma etapa encontrar bloqueio, registrar causa, evidência e próximo passo sem avançar artificialmente as caixas seguintes.

## 0. Bootstrap e limites do projeto

- [x] Criar crate Rust independente `superiorteams-video-effects` em `crates/video-effects`.
- [x] Definir dependência de produção vazia: sem Tauri, RTC, Graph ou Native Media Engine.
- [x] Definir Native Media Engine como dependência permitida somente para testes/harness de hardware.
- [x] Criar fronteiras iniciais domain/application/ports/adapters sem introduzir processamento prematuro.
- [x] Documentar arquitetura, política de plataformas, reverse engineering e qualidade em `AGENTS.md`.
- [x] Criar roadmap sequencial com gates verificáveis.
- [ ] Validar bootstrap com `cargo fmt`, `cargo check` e inspeção de dependências sem iniciar captura/permissões.
- [ ] Registrar primeiro commit/revisão do bootstrap e confirmar que os arquivos existentes da engine foram preservados na movimentação.

## 1. Evidência reversa e requisitos visuais

- [ ] Ler e mapear todos os achados existentes do Teams em `docs/meeting-background-effects-reverse-engineering.md`.
- [ ] Separar em documento de referência: observações confirmadas, inferências, hipóteses e incógnitas.
- [ ] Revisar bridge/runtime, símbolos nativos, logs e configuração acessível legalmente; não contornar TCC, sandbox ou acesso negado.
- [ ] Definir cenários visuais repetíveis: cabelo, mãos, movimento, óculos, fundo de baixo contraste, iluminação variável e oclusão.
- [ ] Definir protocolo para comparar Teams e candidato com a mesma câmera, resolução, iluminação, movimento e modo de efeito.
- [ ] Definir política de privacidade das evidências: não salvar vídeo/imagem de reunião sem autorização explícita; preferir métricas locais e fixtures sintéticas.
- [ ] Se a reunião ao vivo for necessária, preparar antes roteiro, dados a observar, duração e retenção; solicitar ao usuário o início da observação apenas nesse ponto.
- [ ] Registrar os comportamentos de referência e suas limitações em `docs/reverse-engineering.md` antes de escolher algoritmo/modelo.

## 2. Contratos e arquitetura hexagonal

- [ ] Definir tipos de domínio para efeito, qualidade, capacidades, estado da sessão, erros e diagnóstico.
- [ ] Definir contrato de frame/surface: formato, layout, cor/HDR, timestamp, ownership, lifetime, sincronização GPU e política de retenção.
- [ ] Definir ports mínimos para inferência, refinamento temporal, composição, import/export de superfícies, descoberta de capabilities e métricas.
- [ ] Definir API pública de open/configure/process/reconfigure/stop/reopen sem tipos Tauri ou SDKs nativos.
- [ ] Definir negotiated session plan no início da sessão; seleção por frame não pode descobrir providers ou alocar pools.
- [ ] Definir bounded backpressure: descarte de vídeo antigo, limites de frames/superfícies em voo e cleanup em cancelamento/falha parcial.
- [ ] Criar testes unitários de contratos, validação, transições e negociação com fakes, sem hardware.
- [ ] Aprovar e documentar qualquer extensão neutra necessária na API da Native Media Engine; não incluir política de efeitos nela.
- [ ] Confirmar compilação dos contratos comuns em macOS, Linux e Windows sem dependências nativas de efeito.

## 3. Seleção do modelo/runtime por evidência

- [ ] Definir matriz de modelos candidatos, qualidade temporal, licença, tamanho, origem, checksum e restrições de redistribuição.
- [ ] Avaliar segmentação de pessoa em vídeo, não apenas imagem isolada; registrar estado temporal e limites de cada candidato.
- [ ] Verificar operadores e precisão dos modelos para cada runtime pretendido.
- [ ] Fazer spike no Mac comparando CoreML nativo e ONNX Runtime com CoreML EP, incluindo caminho real de entrada do frame.
- [ ] Medir inicialização, memória, latência p50/p95/p99 e estabilidade de inferência na resolução/FPS-alvo.
- [ ] Registrar providers efetivos, partições do grafo e operações em CPU; nunca inferir ANE/GPU pelo nome do provider.
- [ ] Medir conversões e transferências CPU↔GPU separadas da inferência.
- [ ] Selecionar modelo/runtime somente após qualidade, licença, desempenho e interop nativa passarem critérios documentados.
- [ ] Manter alternativa/fallback com diagnóstico explícito e declarar seus custos.

## 4. Adapter macOS de superfície nativa e zero-copy

- [ ] Usar Native Media Engine em teste de integração para obter frames e capabilities do hardware; não abrir câmera por uma segunda implementação paralela.
- [ ] Implementar importação/lease de CVPixelBuffer/IOSurface no adapter macOS com lifetime e sincronização definidos.
- [ ] Implementar exportação de superfície compatível com preview e consumidor/encoder sem readback para CPU.
- [ ] Criar testes de ownership, liberação, sincronização, formatos incompatíveis e erro durante import/export.
- [ ] Instrumentar cópias CPU, readbacks, uploads, conversões GPU, alocações e buffers em voo por estágio.
- [ ] Demonstrar por teste/evidência a rota acelerada sem round-trip de pixels pela CPU; qualquer exceção deve aparecer como fallback explícito.
- [ ] Testar pool cheio, frame atrasado, descarte, stop imediato e recuperação após falha parcial.

## 5. Segmentação e máscara temporal

- [ ] Implementar adapter macOS do runtime/modelo selecionado atrás do port de inferência.
- [ ] Definir preprocessing e postprocessing reproduzíveis e específicos ao contrato do modelo.
- [ ] Preservar estado temporal isolado por sessão/câmera e resetá-lo corretamente em troca de source/format/stop.
- [ ] Implementar estabilidade temporal sem bloquear captura nem criar fila crescente.
- [ ] Implementar refinamento de bordas e máscara em resolução adequada; registrar custo e tradeoffs de qualidade.
- [ ] Criar fixtures sintéticas com máscara conhecida para validar alinhamento, timestamps, formato, faixa e bordas.
- [ ] Criar avaliação visual repetível dos cenários difíceis listados na seção 1.
- [ ] Comparar segmentação com Teams e registrar erros observáveis (falsos positivos/negativos, vazamento, serrilhado, tremulação).
- [ ] Não avançar para composição final se a máscara ainda falhar nos critérios visuais acordados.

## 6. Composição GPU macOS

- [ ] Implementar blur de fundo no adapter Metal, mantendo pessoa nítida e máscara refinada.
- [ ] Implementar substituição de fundo com tratamento de escala, cor, alpha e aspect ratio.
- [ ] Manter frame e máscaras em superfícies GPU; não efetuar readback no caminho acelerado.
- [ ] Testar contornos finos, cabelo, mãos, oclusão, movimento, fundos claros/escuros e variação temporal.
- [ ] Testar metadados de cor e conversão HDR/SDR aplicáveis ao formato de entrada e saída.
- [ ] Implementar descarte de frame antigo e limite de composição em voo sob sobrecarga.
- [ ] Medir composição Metal separadamente da latência captura→efeito→saída.
- [ ] Comparar blur/substituição com a referência em condições controladas e registrar regressões.

## 7. Sessão pública e resiliência

- [ ] Implementar lifecycle público open/configure/process/reconfigure/stop/reopen.
- [ ] Cobrir mudança de resolução/FPS/formato, troca de câmera, hotplug, permissão revogada e perda do dispositivo.
- [ ] Cobrir falha de runtime/modelo, fallback CPU, falta de memória/pool e erro Metal com estado acionável.
- [ ] Garantir cleanup idempotente de sessões, modelos, superfícies e command buffers após sucesso e falha.
- [ ] Testar duas sessões independentes e comprovar isolamento da máscara/estado temporal.
- [ ] Testar soak em release pelo período definido e comprovar ausência de crescimento sustentado de memória/fila.
- [ ] Expor diagnóstico: versão/modelo, provider real, modo qualidade, formatos, fallbacks, latências, FPS/drops, cópias/readbacks e memória.

## 8. Integração futura com Tauri

- [ ] Consumir a API standalone do crate no backend Tauri, sem mover domínio/algoritmo para comandos ou UI.
- [ ] Conectar controles de pré-ingresso e reunião ao mesmo serviço/sessão de efeitos.
- [ ] Garantir que preview local e vídeo codificado usem a mesma superfície processada e timestamp coerente.
- [ ] Substituir o caminho antigo de efeitos somente depois de comprovar a nova rota ponta a ponta.
- [ ] Remover APIs/estados de efeito legados da UI depois de confirmar equivalência funcional e recuperação.
- [ ] Testar desligar/trocar efeitos durante sessão e manter fallback de vídeo utilizável.

## 9. Portabilidade — implementação futura, não bloqueio do Mac

### Linux

- [ ] Mapear superfície compartilhável do Native Media Engine, compositor, GPU/driver e runtime de inferência por capability.
- [ ] Projetar adapters para Vulkan e opções de runtime suportadas sem presumir NVIDIA/AMD/Intel.
- [ ] Evitar cópia CPU no caminho acelerado quando a combinação de driver/runtime permitir; reportar fallback real.
- [ ] Criar testes de contrato comuns executáveis em qualquer host e testes nativos em runners Linux.
- [ ] Validar perfis Linux reais e registrar distribuição, compositor, GPU, driver, runtime e resultado.

### Windows

- [ ] Mapear compartilhamento de superfícies D3D e runtime de inferência suportado em máquinas-alvo.
- [ ] Projetar adapters nativos sem afetar os adapters macOS/Linux.
- [ ] Evitar cópia CPU no caminho acelerado quando a combinação de runtime e superfície permitir; reportar fallback real.
- [ ] Criar testes de contrato comuns e testes nativos em runners Windows.
- [ ] Validar configurações reais de GPU/driver/runtime e registrar os resultados por hardware.

## 10. Gate final de qualidade e conclusão

- [ ] Executar toda a suíte unitária do crate e todos os testes de integração aplicáveis.
- [ ] Executar formatação, lint e build em release para macOS; preservar resultados dos outros SOs sem alegar validação nativa inexistente.
- [ ] Repetir benchmark baseline/candidato com mesmo Mac, câmera, modelo, resolução, FPS, cena e duração.
- [ ] Reportar p50/p95/p99, FPS, drops, latência ponta a ponta, CPU, GPU quando disponível, RSS, filas, cópias/readbacks e energia quando confiável.
- [ ] Revisar visualmente os cenários da seção 1 e documentar evidência, limitações conhecidas e fallback.
- [ ] Confirmar que nenhuma tarefa anterior do roadmap foi pulada e que todos os critérios estão sustentados por artefatos.
- [ ] Atualizar este roadmap somente após revisão das evidências e estado do repositório.
