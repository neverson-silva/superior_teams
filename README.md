# Superior Teams

Base desktop app built with Tauri 2, React, TypeScript, Vite, Tailwind CSS 4, and Zustand. The default React screen is intentionally empty.

## Development

```sh
npm install
npm run tauri dev
```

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
