# Superior Teams GPUI

## Desenvolvimento

Use Rust estável 1.100 ou mais recente (`rustup update stable`). O
[GPUI 0.3.0](https://github.com/zed-industries/gpui/releases/tag/v0.3.0)
usa APIs da biblioteca padrão estabilizadas no Rust 1.100.

Execute o launcher pela raiz do repositório. Por padrão, ele inicia o watcher
do GPUI com hot patch:

```sh
./crates/superior_gpui/dev
```

Também pode ser chamado como `./dev` de dentro deste crate. Para rodar sem
watcher, use `--no-watch` (ou `cargo run` diretamente):

```sh
./crates/superior_gpui/dev --no-watch
```

## Hot reload

Com o [dx 0.7.10](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.10) no `PATH`, o modo padrão equivale a `--watch`. Essa flag e `--hot-reload` também podem ser passadas explicitamente:

```sh
./crates/superior_gpui/dev --watch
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

