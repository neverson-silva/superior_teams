# Superior Teams

Base desktop app built with Tauri 2, React, TypeScript, Vite, Tailwind CSS 4, and Zustand. The default React screen is intentionally empty.

## Development

```sh
npm install
npm run tauri dev
```

## Automação KDE Wayland com kwin-mcp

O Codex carrega o servidor MCP deste workspace pela configuração local do projeto.
Em uma sessão Plasma 6 Wayland, com Python 3.12+ e os módulos de sistema
PyGObject, dbus-python e Pillow disponíveis, instale a versão usada no projeto.

```sh
python3 -m venv --system-site-packages artifacts/kwin-mcp/venv
artifacts/kwin-mcp/venv/bin/python -m pip install kwin-mcp==0.12.0
codex mcp get kwin-mcp
```

Em uma nova sessão do Codex aberta neste projeto confiável, use `session_connect`
com `enable_accessibility=true` para inspecionar o seletor nativo do KDE pela
árvore AT-SPI. O teste abaixo abre o seletor, clica na fonte pedida pelo nome
exato e verifica a chegada de quadros via PipeWire. Ele usa a sessão gráfica
ativa e encerra a captura ao final.

```sh
artifacts/kwin-mcp/venv/bin/python .codex/test-portal-picker.py --source 'Tela do laptop'
```

Use o nome exibido para o monitor ou a janela no seletor. Se o KDE estiver em
outro idioma, passe também o título exato do diálogo em `--dialog-title`.

Para exercitar uma interrupção de captura na sessão KDE real, mantenha um
segundo monitor ativo e execute:

```sh
./hotplug-test.sh --monitor
```

O script compartilha o monitor externo pelo portal, desativa temporariamente
sua saída no KScreen, observa o encerramento da captura e reabre o portal para
confirmar a recuperação. Ele reativa a saída e restaura o layout original ao
terminar. Esse ensaio simula a retirada do monitor na pilha KDE/Portal com o
cabo ainda conectado. Uma verificação do sinal físico HDMI/DisplayPort exige
um dispositivo de teste de hotplug.

Para exercitar a remoção e a recuperação de uma câmera USB durante a captura,
execute:

```sh
cargo build --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-engine-lab
./hotplug-test.sh --camera
```

O teste pede `sudo` uma vez e alterna `authorized` apenas na Logitech C920 que
confere com fabricante, modelo e serial configurados no script. Ele confirma
que os nós V4L2 da C920 somem e voltam, que a webcam integrada continua presente,
que a captura aberta se recupera com quadros e que uma nova captura também
recebe quadros. A senha não é gravada nem configurada no `sudoers`. O kernel
documenta esse controle em
[USB authorization](https://docs.kernel.org/usb/authorization.html). O ensaio
remove e vincula novamente o dispositivo no sistema operacional; não corta
fisicamente VBUS nem substitui retirar o cabo.

Também foi tentado o controle `port/<n>/disable` do hub. Nesta máquina, ele
gerou eventos USB de desconexão e reconexão, mas a inicialização UVC da C920
teve timeouts e recuperação inconsistente. O kernel informa que o corte de
VBUS por esse controle depende de suporte do hub
([interface `disable`](https://github.com/torvalds/linux/blob/master/Documentation/ABI/testing/sysfs-bus-usb)).
Para validar o sinal elétrico de hotplug, use um hub com chaveamento de energia
por porta ou um dispositivo de teste dedicado.

O script Bash na raiz também aceita `--all` para rodar monitor e câmera em
sequência. Use `--help` para ver todos os parâmetros; `--connector`, `--source`
e `--camera-serial` permitem apontar para outro monitor ou câmera compatível.
Depois de `--`, argumentos restantes são repassados ao teste Python do modo
escolhido.

## Zustand with file persistence

Global state lives in `src/stores/`. Zustand stores are not persisted by default. For a store that should be saved between app launches, wrap it with Zustand's `persist` middleware and the Tauri JSON storage adapter:

```ts
import { create } from "zustand";
import { persist } from "zustand/middleware";
import { createTauriJSONStorage } from "../lib/tauri-storage";

type PreferencesState = {
  compactMode: boolean;
  setCompactMode: (compactMode: boolean) => void;
};

export const usePreferencesStore = create<PreferencesState>()(
  persist(
    (set) => ({
      compactMode: false,
      setCompactMode: (compactMode) => set({ compactMode }),
    }),
    {
      name: "preferences",
      storage: createTauriJSONStorage(),
    },
  ),
);
```

The plugin stores persisted values in `zustand-state.json` under Tauri's app data directory. Use a unique `name` for each persisted Zustand store. The Tauri plugin registration and `store:default` capability are already configured.

See [AGENTS.md](./AGENTS.md) for engineering conventions and [DESIGN.MD](./DESIGN.MD) for the unified light/dark design system.
