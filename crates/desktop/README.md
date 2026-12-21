# Superior Teams Desktop

## Desenvolvimento

Use Rust estável 1.100 ou mais recente (`rustup update stable`). O
[GPUI 0.3.0](https://github.com/zed-industries/gpui/releases/tag/v0.3.0)
usa APIs da biblioteca padrão estabilizadas no Rust 1.100.

Execute o launcher pela raiz do repositório. No macOS ele compila e abre o
`.app` de desenvolvimento. Nos demais sistemas ele usa `cargo run`.
O build reutiliza os artefatos em `crates/target` e habilita
`SUPERIOR_TROUTER_TRACE=1` por padrão.

```sh
./crates/desktop/dev
```

Também pode ser chamado como `./dev` de dentro deste crate. Para desativar
`SUPERIOR_TROUTER_TRACE`, use `--no-trace` (ou `SUPERIOR_TROUTER_TRACE=0`):

```sh
./crates/desktop/dev --no-trace
```

## Hot reload

Com o [dx 0.7.10](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.10) no `PATH`, passe `--watch` ou `--hot-reload` para iniciar o watcher do GPUI com hot patch (usando o mesmo `CARGO_TARGET_DIR`):

```sh
./crates/desktop/dev --watch
```

O launcher inicia `dx serve` em modo desktop com hot patching e habilita
`gpui/hot-reload` no perfil `hot-reload`. O launcher usa o formato de cache
que o `dx` 0.7 reconhece para capturar os argumentos do linker a cada sessão
com Cargo 1.100. O binário contém as views para que o `dx` 0.7 as inclua nos
patches. Ao salvar mudanças no corpo
de `Render::render`, o GPUI pode aplicar o patch e redesenhar a janela mantendo
o estado aberto. Reinicie para aplicar mudanças no layout de structs, na
inicialização ou nas dependências. O `dx` é a ferramenta de desenvolvimento
usada pela [integração oficial do GPUI](https://github.com/zed-industries/zed/pull/65738).

## Notificações do desktop

No macOS, `./crates/desktop/dev` abre o bundle com a identidade usada
pelo Centro de Notificações. Na primeira abertura o app solicita notificações,
câmera, microfone e gravação de tela em sequência. O macOS guarda as decisões.
Depois de uma recusa, você pode liberar o acesso nos Ajustes do Sistema.
Algumas versões do macOS pedem para reabrir o app após liberar a gravação de tela.

No Linux, o app escolhe a posição pelo ambiente gráfico. O GNOME apresenta
um banner personalizado por vez e mantém os demais em fila. Com a extensão
opcional, os avisos aguardam a liberação do centro superior. Sem a extensão,
aparecem no canto inferior direito. Desktops sem posição conhecida e falhas
de apresentação usam o serviço `org.freedesktop.Notifications` da sessão.
Quando o desktop oferece
apenas botões, **Responder** abre o chat e foca seu campo de mensagem. O
pacote Linux deve instalar
[`com.superiorteams.SuperiorTeams.desktop`](packaging/com.superiorteams.SuperiorTeams.desktop)
na pasta de aplicações do desktop para associar o indicador ao launcher.

Em **Configurações → Notificações** você pode ocultar prévias, receber apenas
suas menções e silenciar mensagens durante chamadas. A prévia começa oculta. O silêncio durante
chamadas começa desligado e se aplica somente aos avisos de mensagem.
