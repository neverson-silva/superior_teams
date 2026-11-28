import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { readAppError } from "../lib/app-error";
import { shouldRetainAccountCacheDuringSignIn } from "../lib/account-identity";

export type AuthStatus = {
  authenticated: boolean;
  canSignIn: boolean;
  signInPending?: boolean;
  signInError?: AuthIssue | null;
};
export type AuthIssue = { code?: string; message: string };
export type CurrentUserProfile = {
  id: string;
  displayName: string | null;
  mail: string | null;
  userPrincipalName: string | null;
};
const REAUTHENTICATION_CODES = new Set([
  "auth_required",
]);
const AUTH_STARTUP_IPC_DEADLINE_MS = 12_000;
const LOCAL_ACCOUNT_READ_IPC_DEADLINE_MS = 12_000;
const LOCAL_ACCOUNT_CLEAR_IPC_DEADLINE_MS = 22_000;

let authInitialization: Promise<void> | null = null;
let profileLoad: Promise<void> | null = null;

async function prepareLocalAccountCache() {
  const hasKnownIdentity = await withDeadline(
    invoke<boolean>("has_local_account_identity"),
    LOCAL_ACCOUNT_READ_IPC_DEADLINE_MS,
    "local_account_read_timeout",
  );
  if (!hasKnownIdentity) {
    await withDeadline(
      invoke("clear_local_account_data"),
      LOCAL_ACCOUNT_CLEAR_IPC_DEADLINE_MS,
      "local_account_clear_timeout",
    );
  }
}

async function loadCachedCurrentUserProfile() {
  return withDeadline(
    invoke<CurrentUserProfile | null>("get_cached_current_user_profile"),
    LOCAL_ACCOUNT_READ_IPC_DEADLINE_MS,
    "local_profile_read_timeout",
  ).catch(() => null);
}

function withDeadline<T>(promise: Promise<T>, timeoutMs: number, code: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(() => reject({
      code,
      message: "A inicialização local demorou demais. Tente novamente.",
    }), timeoutMs);
    promise.then(
      (value) => { window.clearTimeout(timer); resolve(value); },
      (error) => { window.clearTimeout(timer); reject(error); },
    );
  });
}

export function isReauthenticationIssue(issue: AuthIssue | null | undefined) {
  return Boolean(issue?.code && REAUTHENTICATION_CODES.has(issue.code));
}

type AuthStore = {
  status: "checking" | "authenticated" | "needs-attention" | "anonymous";
  initialized: boolean;
  canSignIn: boolean;
  signingIn: boolean;
  issue: AuthIssue | null;
  connectionState: "unknown" | "checking" | "connected" | "disconnected";
  connectionIssue: AuthIssue | null;
  currentUserProfile: CurrentUserProfile | null;
  profileVerified: boolean;
  profileIssue: AuthIssue | null;
  profileReady: boolean;
  profileCacheSafe: boolean;
  dataRetryVersion: number;
  dataRetrying: boolean;
  dataRetryResult: "success" | "failure" | null;
  dataRetryMessage: string | null;
  initialize: () => Promise<void>;
  verifySession: () => Promise<AuthStatus | null>;
  validateChatSession: () => Promise<boolean>;
  loadCurrentUserProfile: (force?: boolean) => Promise<void>;
  startSignIn: () => Promise<boolean>;
  requireReauthentication: (issue: AuthIssue) => void;
  setConnectionIssue: (issue: AuthIssue | null) => void;
  clearReauthentication: () => void;
  requestDataRetry: () => void;
  finishDataRetry: (success: boolean, message?: string) => void;
  expireSession: (issue?: AuthIssue) => void;
};

export const useAuthStore = create<AuthStore>((set, get) => ({
  status: "checking",
  initialized: false,
  canSignIn: false,
  signingIn: false,
  issue: null,
  connectionState: "unknown",
  connectionIssue: null,
  currentUserProfile: null,
  profileVerified: false,
  profileIssue: null,
  profileReady: false,
  profileCacheSafe: false,
  dataRetryVersion: 0,
  dataRetrying: false,
  dataRetryResult: null,
  dataRetryMessage: null,
  initialize: () => {
    if (get().initialized) return Promise.resolve();
    if (authInitialization) return authInitialization;

    const request = (async () => {
      try {
        const result = await withDeadline(
          invoke<AuthStatus>("auth_status"),
          AUTH_STARTUP_IPC_DEADLINE_MS,
          "auth_status_timeout",
        );
        if (result.authenticated) {
          try {
            await prepareLocalAccountCache();
          } catch (error) {
            const issue = readAppError(error, "Não foi possível proteger o histórico local desta conta.");
            set({
              initialized: true,
              status: "authenticated",
              connectionState: "checking",
              canSignIn: result.canSignIn,
              issue: null,
              currentUserProfile: null,
              profileVerified: false,
              profileIssue: issue,
              profileReady: true,
              profileCacheSafe: false,
            });
            return;
          }
        }
        const hasLocalIdentity = result.authenticated
          ? true
          : await invoke<boolean>("has_local_account_identity").catch(() => false);
        const cachedProfile = result.authenticated || hasLocalIdentity
          ? await loadCachedCurrentUserProfile()
          : null;
        set({
          initialized: true,
          status: result.authenticated ? "authenticated" : hasLocalIdentity ? "needs-attention" : "anonymous",
          connectionState: result.authenticated ? "checking" : "unknown",
          canSignIn: result.canSignIn,
          issue: hasLocalIdentity && !result.authenticated ? {
            code: "auth_required",
            message: "A sessão Teams precisa ser renovada. Seu histórico local continua disponível.",
          } : null,
          currentUserProfile: cachedProfile,
          profileVerified: false,
          profileIssue: null,
          profileReady: true,
          profileCacheSafe: result.authenticated || hasLocalIdentity,
        });
      } catch (error) {
        const issue = readAppError(error, "Ocorreu um erro ao acessar a conta Microsoft.");
        if (isReauthenticationIssue(issue)) {
          try {
            await prepareLocalAccountCache();
            const cachedProfile = await loadCachedCurrentUserProfile();
            set({
              initialized: true,
              status: "needs-attention",
              canSignIn: true,
              issue,
              currentUserProfile: cachedProfile,
              profileVerified: false,
              profileReady: true,
              profileCacheSafe: true,
            });
          } catch {
            set({ initialized: true, status: "needs-attention", canSignIn: true, issue, currentUserProfile: null, profileVerified: false, profileReady: true, profileCacheSafe: false });
          }
        } else {
          set({
            initialized: true,
            status: "anonymous",
            canSignIn: issue.code !== "browser_unavailable",
            issue,
            currentUserProfile: null,
            profileVerified: false,
            profileIssue: null,
            profileReady: true,
            profileCacheSafe: false,
          });
        }
      }
    })();
    authInitialization = request.finally(() => { authInitialization = null; });
    return authInitialization;
  },
  verifySession: async () => {
    try {
      const result = await invoke<AuthStatus>("auth_status");
      let cacheSafe = false;
      let cacheIssue: AuthIssue | null = null;
      if (result.authenticated) {
        try {
          await prepareLocalAccountCache();
          cacheSafe = true;
        } catch (error) {
          cacheIssue = readAppError(error, "Não foi possível proteger o histórico local desta conta.");
        }
      }
      set({
        status: result.authenticated ? "authenticated" : "anonymous",
        connectionState: result.authenticated ? get().connectionState : "unknown",
        canSignIn: result.canSignIn,
        issue: null,
        profileReady: true,
        profileCacheSafe: result.authenticated ? cacheSafe : false,
        profileIssue: cacheIssue,
      });
      if (result.authenticated && cacheSafe) {
        await get().validateChatSession();
        void get().loadCurrentUserProfile(true);
      }
      return result;
    } catch (error) {
      const issue = readAppError(error, "Ocorreu um erro ao verificar a sessão Microsoft.");
      if (isReauthenticationIssue(issue)) {
        set({ status: "needs-attention", connectionState: "unknown", canSignIn: true, issue });
      } else {
        set({ status: "anonymous", connectionState: "unknown", canSignIn: issue.code !== "browser_unavailable", issue });
      }
      return null;
    }
  },
  validateChatSession: async () => {
    try {
      await invoke("validate_chat_session");
      const state = get();
      if (state.status === "needs-attention" && isReauthenticationIssue(state.issue)) {
        set({ status: "authenticated", issue: null });
      }
      return true;
    } catch (error) {
      const issue = readAppError(error, "Não foi possível validar a sessão Teams.");
      if (isReauthenticationIssue(issue)) get().requireReauthentication(issue);
      else get().setConnectionIssue(issue);
      return false;
    }
  },
  loadCurrentUserProfile: (force = false) => {
    if (profileLoad) {
      if (!force) return profileLoad;
      return profileLoad.then(() => get().currentUserProfile
        ? undefined
        : get().loadCurrentUserProfile(true));
    }
    if (!force && get().profileReady) return Promise.resolve();
    // A profile refresh is auxiliary: once the durable session and local cache
    // are ready, keep Chat mounted while Graph /me resolves in the background.
    if (!get().profileReady || !get().profileCacheSafe) set({ profileReady: false });
    const request = (async () => {
      try {
        const profile = await invoke<CurrentUserProfile>("current_user_profile");
        set({
          currentUserProfile: profile,
          profileVerified: true,
          profileIssue: null,
          profileReady: true,
          profileCacheSafe: true,
        });
      } catch (error) {
        const profileIssue = readAppError(error, "Não foi possível confirmar a identidade da conta Microsoft.");
        try {
          if (!get().profileCacheSafe) await prepareLocalAccountCache();
          set({
            currentUserProfile: get().currentUserProfile,
            profileVerified: false,
            profileIssue,
            profileReady: true,
            profileCacheSafe: true,
          });
        } catch (clearError) {
          set({
            currentUserProfile: null,
            profileVerified: false,
            profileIssue: readAppError(clearError, "Não foi possível proteger o cache desta conta."),
            profileReady: true,
            profileCacheSafe: false,
          });
        }
      }
    })();
    profileLoad = request.finally(() => { profileLoad = null; });
    return profileLoad;
  },
  startSignIn: async () => {
    if (get().signingIn) return false;
    set((state) => ({
      signingIn: true,
      // Reauthentication must not blank an already account-scoped local
      // session. The cached ID/photos power the profile avatar and the
      // SQLite-backed Favorites/custom sections while the embedded WebView
      // is open. A first sign-in still starts with an empty identity.
      currentUserProfile: shouldRetainAccountCacheDuringSignIn(state.status, state.profileCacheSafe)
        ? state.currentUserProfile
        : null,
      profileReady: shouldRetainAccountCacheDuringSignIn(state.status, state.profileCacheSafe),
      profileCacheSafe: shouldRetainAccountCacheDuringSignIn(state.status, state.profileCacheSafe),
      profileVerified: state.profileVerified,
      issue: state.status === "needs-attention" && isReauthenticationIssue(state.issue) ? state.issue : null,
    }));
    try {
      await invoke("start_sign_in");
      const deadline = Date.now() + 10 * 60 * 1000;
      let complete = false;
      while (Date.now() < deadline) {
        await new Promise((resolve) => window.setTimeout(resolve, 900));
        const current = await invoke<AuthStatus>("auth_status");
        if (current.signInError) throw current.signInError;
        if (current.signInPending) continue;
        if (current.authenticated) { complete = true; break; }
        if (!current.signInPending) {
          throw { code: "auth_cancelled", message: "A janela de entrada Microsoft foi fechada." };
        }
      }
      if (!complete) {
        set({ signingIn: false, status: "needs-attention", canSignIn: true });
        return false;
      }
      await invoke("show_startup_splash_after_sign_in");
      if (!await get().validateChatSession()) {
        set({ signingIn: false, status: "needs-attention", canSignIn: true });
        return false;
      }
      try {
        await prepareLocalAccountCache();
      } catch (error) {
        const issue = readAppError(error, "Não foi possível proteger o histórico local desta conta.");
        set({
          status: "authenticated", connectionState: "checking", canSignIn: true, signingIn: false,
          issue: null, profileVerified: false, profileIssue: issue, profileReady: true, profileCacheSafe: false,
        });
        return false;
      }
      set({
        status: "authenticated", connectionState: "checking", canSignIn: true, signingIn: false,
        issue: null, profileVerified: false, profileIssue: null, profileReady: true, profileCacheSafe: true,
      });
      void get().loadCurrentUserProfile(true);
      return true;
    } catch (error) {
      const issue = readAppError(error, "Ocorreu um erro ao conectar à conta Microsoft.");
      if (issue.code === "auth_cancelled") {
        set({ signingIn: false });
        return false;
      }
      if (isReauthenticationIssue(issue)) {
        set({ status: "needs-attention", connectionState: "unknown", canSignIn: true, signingIn: false, issue });
        return false;
      }
      set((state) => ({
        status: state.status === "needs-attention" ? "needs-attention" : state.status,
        signingIn: false,
        issue: state.status === "needs-attention" && isReauthenticationIssue(state.issue) ? state.issue : issue,
      }));
      return false;
    }
  },
  requireReauthentication: (issue) => {
    set({ status: "needs-attention", issue, connectionState: "unknown", connectionIssue: null, dataRetrying: false });
    void get().startSignIn();
  },
  setConnectionIssue: (connectionIssue) => set({
    connectionIssue,
    connectionState: connectionIssue ? "disconnected" : "connected",
  }),
  clearReauthentication: () => set({ status: "authenticated", issue: null, connectionIssue: null, dataRetrying: false }),
  requestDataRetry: () => set((state) => ({
    dataRetryVersion: state.dataRetryVersion + 1,
    dataRetrying: true,
    dataRetryResult: null,
    dataRetryMessage: null,
  })),
  finishDataRetry: (success, message) => set({
    dataRetrying: false,
    dataRetryResult: success ? "success" : "failure",
    dataRetryMessage: message ?? null,
  }),
  expireSession: (issue) => set({
    status: "anonymous",
    connectionState: "unknown",
    issue: issue ?? null,
    connectionIssue: null,
    currentUserProfile: null,
    profileVerified: false,
    profileIssue: null,
    profileReady: false,
    profileCacheSafe: false,
  }),
}));
