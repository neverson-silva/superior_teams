import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect } from "react";
import { useStore } from "zustand";
import { canUseCachedAccountIdentity } from "../lib/account-identity";
import { accountTimeZoneStore, normalizeTimeZone, setAccountTimeZone } from "../lib/date-time";
import { useAuthStore } from "./auth.store";

const REFRESH_INTERVAL_MS = 5 * 60_000;
const storagePrefix = "superior-teams.account-time-zone.v1:";

function currentAccountId(state: ReturnType<typeof useAuthStore.getState>) {
  return canUseCachedAccountIdentity(state.status, state.profileCacheSafe)
    ? state.currentUserProfile?.id.trim().toLowerCase().replace(/^8:orgid:/, "")
    : undefined;
}

function readTimeZone(value: string | null) {
  try {
    if (!value) return null;
    const { timeZone, fetchedAt } = JSON.parse(value);
    const zone = typeof timeZone === "string" ? normalizeTimeZone(timeZone) : undefined;
    if (zone && Number.isFinite(fetchedAt)) return { timeZone: zone, fetchedAt: Number(fetchedAt) };
  } catch {
    // An invalid cache entry is equivalent to a missing preference.
  }
  return null;
}

function readCachedTimeZone(key: string) {
  try {
    return readTimeZone(window.localStorage.getItem(key));
  } catch {
    return null;
  }
}

export function useAccountTimeZone() {
  return useStore(accountTimeZoneStore, (state) => state.timeZone);
}

export function useSyncAccountTimeZone() {
  const accountId = useAuthStore(currentAccountId);
  const authenticated = useAuthStore((state) => state.status === "authenticated");
  const retryVersion = useAuthStore((state) => state.dataRetryVersion);
  const key = accountId ? storagePrefix + accountId : null;

  useLayoutEffect(() => {
    setAccountTimeZone(key ? readCachedTimeZone(key)?.timeZone : undefined);
  }, [key]);

  useEffect(() => {
    if (!key || !accountId || !isTauri()) {
      const updateDeviceZone = () => setAccountTimeZone();
      window.addEventListener("focus", updateDeviceZone);
      return () => window.removeEventListener("focus", updateDeviceZone);
    }
    let active = true;
    let pending = false;
    let hasAccountZone = Boolean(readCachedTimeZone(key));
    let lastAttempt = 0;

    const refresh = async () => {
      if (!active || currentAccountId(useAuthStore.getState()) !== accountId) return;
      const cached = readCachedTimeZone(key);
      const now = Date.now();
      if (cached) {
        hasAccountZone = true;
        setAccountTimeZone(cached.timeZone);
      } else if (!hasAccountZone) setAccountTimeZone();
      if (!authenticated || pending || now - lastAttempt < REFRESH_INTERVAL_MS
        || (cached && now - cached.fetchedAt < REFRESH_INTERVAL_MS)) return;
      pending = true;
      lastAttempt = now;
      try {
        const result = await invoke<string | null>("get_account_time_zone", { accountId });
        const auth = useAuthStore.getState();
        if (!active || auth.status !== "authenticated" || currentAccountId(auth) !== accountId) return;
        const timeZone = normalizeTimeZone(result);
        if (!timeZone) return;
        hasAccountZone = true;
        setAccountTimeZone(timeZone);
        try {
          window.localStorage.setItem(key, JSON.stringify({ timeZone, fetchedAt: Date.now() }));
        } catch {
          // The account preference still applies in this window without a cache.
        }
      } catch (error) {
        if (active && import.meta.env.DEV) console.debug("[calendar] account-time-zone unavailable", error);
      } finally {
        pending = false;
      }
    };

    const onStorage = (event: StorageEvent) => {
      if (event.key !== key || currentAccountId(useAuthStore.getState()) !== accountId) return;
      const timeZone = readTimeZone(event.newValue)?.timeZone;
      hasAccountZone = Boolean(timeZone);
      setAccountTimeZone(timeZone);
    };
    void refresh();
    window.addEventListener("focus", refresh);
    window.addEventListener("storage", onStorage);
    return () => {
      active = false;
      window.removeEventListener("focus", refresh);
      window.removeEventListener("storage", onStorage);
    };
  }, [accountId, authenticated, key, retryVersion]);
}
