import { LazyStore } from "@tauri-apps/plugin-store";
import { createJSONStorage, type StateStorage } from "zustand/middleware";

const store = new LazyStore("zustand-state.json");

/**
 * Zustand StateStorage backed by Tauri's app-data JSON store.
 * It is lazy: the file is only accessed when a persisted Zustand store uses it.
 */
export const tauriStateStorage: StateStorage = {
  async getItem(name) {
    return (await store.get<string>(name)) ?? null;
  },
  async setItem(name, value) {
    await store.set(name, value);
    await store.save();
  },
  async removeItem(name) {
    await store.delete(name);
    await store.save();
  },
};

/** Pass this to Zustand's persist middleware to opt a store into file persistence. */
export const createTauriJSONStorage = () =>
  createJSONStorage(() => tauriStateStorage);

export const watchTauriStorageKey = (name: string, onChange: () => void) =>
  store.onKeyChange<string>(name, onChange);
