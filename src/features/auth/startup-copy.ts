export type StartupLocale = "pt-BR" | "en";

export type StartupStage =
  | "restoring-session"
  | "confirming-account"
  | "connecting-microsoft"
  | "syncing-catalog"
  | "syncing-messages"
  | "opening-saved-chats"
  | "preparing-window"
  | "waiting-for-window"
  | "retrying"
  | "startup-timeout"
  | "startup-error"
  | "needs-auth";

const copy = {
  "pt-BR": {
    authWindowTitle: "Entrar com a Microsoft · SuperiorTeams",
    tagline: "Conecte-se. Colabore. Vá além.",
    provider: "Autenticação via Microsoft",
    connectTitle: "Conecte sua conta",
    connectBody: "Entre com sua conta Microsoft para abrir suas conversas e sua agenda.",
    reauthTitle: "Conecte sua conta novamente",
    reauthBody: "Sua sessão precisa ser renovada para continuar.",
    signIn: "Continuar com a Microsoft",
    signingIn: "Aguardando a autenticação…",
    retry: "Tentar novamente",
    reload: "Recarregar janela",
    busy: "Preparando o SuperiorTeams…",
    dismiss: "Fechar janela",
    statuses: {
      "restoring-session": "Verificando sua sessão…",
      "confirming-account": "Confirmando sua conta…",
      "connecting-microsoft": "Conectando à Microsoft…",
      "syncing-catalog": "Atualizando suas conversas…",
      "syncing-messages": "Sincronizando conversas recentes…",
      "opening-saved-chats": "Abrindo suas conversas salvas…",
      "preparing-window": "Preparando suas conversas…",
      "waiting-for-window": "Aguardando a janela de conversas…",
      retrying: "Tentando novamente…",
      "startup-timeout": "A inicialização demorou mais que o esperado.",
      "startup-error": "Não foi possível preparar suas conversas.",
      "needs-auth": "Conecte sua conta Microsoft para continuar.",
    },
    pages: (count: number) => `Atualizando suas conversas… ${count} páginas`,
    messagesProgress: (completed: number, total: number) => `Sincronizando conversas recentes… ${completed} de ${total}`,
    genericError: "Não foi possível preparar o SuperiorTeams. Tente novamente.",
    errors: {
      auth_required: "Sua sessão expirou. Conecte sua conta Microsoft novamente.",
      auth_timeout: "A Microsoft está demorando para responder. Tente novamente.",
      browser_unavailable: "Não foi possível abrir a janela de entrada da Microsoft.",
      auth_cancelled: "A entrada foi cancelada.",
      startup_sync_timeout: "A sincronização demorou mais que o esperado. Tente novamente.",
      splash_event_failure: "Não foi possível acompanhar a inicialização. Recarregue a janela para continuar.",
      local_account_read_timeout: "Não foi possível recuperar sua conta local. Tente novamente.",
      local_account_clear_timeout: "Não foi possível preparar a conta local. Tente novamente.",
      profile_cache_unavailable: "Não foi possível preparar os dados da sua conta. Tente novamente.",
    } as Record<string, string>,
  },
  en: {
    authWindowTitle: "Sign in with Microsoft · SuperiorTeams",
    tagline: "Connect. Collaborate. Go further.",
    provider: "Sign-in via Microsoft",
    connectTitle: "Connect your account",
    connectBody: "Sign in with your Microsoft account to open your chats and calendar.",
    reauthTitle: "Reconnect your account",
    reauthBody: "Your session needs to be renewed to continue.",
    signIn: "Continue with Microsoft",
    signingIn: "Waiting for Microsoft…",
    retry: "Try again",
    reload: "Reload window",
    busy: "Preparing SuperiorTeams…",
    dismiss: "Close window",
    statuses: {
      "restoring-session": "Checking your session…",
      "confirming-account": "Confirming your account…",
      "connecting-microsoft": "Connecting to Microsoft…",
      "syncing-catalog": "Updating your chats…",
      "syncing-messages": "Syncing recent chats…",
      "opening-saved-chats": "Opening your saved chats…",
      "preparing-window": "Preparing your chats…",
      "waiting-for-window": "Waiting for the chat window…",
      retrying: "Trying again…",
      "startup-timeout": "Startup is taking longer than expected.",
      "startup-error": "Your chats could not be prepared.",
      "needs-auth": "Connect your Microsoft account to continue.",
    },
    pages: (count: number) => `Updating your chats… ${count} pages`,
    messagesProgress: (completed: number, total: number) => `Syncing recent chats… ${completed} of ${total}`,
    genericError: "SuperiorTeams could not be prepared. Try again.",
    errors: {
      auth_required: "Your session expired. Reconnect your Microsoft account.",
      auth_timeout: "Microsoft is taking longer to respond. Try again.",
      browser_unavailable: "The Microsoft sign-in window could not be opened.",
      auth_cancelled: "Sign-in was canceled.",
      startup_sync_timeout: "Sync is taking longer than expected. Try again.",
      splash_event_failure: "Startup could not be monitored. Reload the window to continue.",
      local_account_read_timeout: "Your local account could not be restored. Try again.",
      local_account_clear_timeout: "Your local account could not be prepared. Try again.",
      profile_cache_unavailable: "Your account data could not be prepared. Try again.",
    } as Record<string, string>,
  },
} satisfies Record<StartupLocale, {
  authWindowTitle: string;
  tagline: string;
  provider: string;
  connectTitle: string;
  connectBody: string;
  reauthTitle: string;
  reauthBody: string;
  signIn: string;
  signingIn: string;
  retry: string;
  reload: string;
  busy: string;
  dismiss: string;
  statuses: Record<StartupStage, string>;
  pages: (count: number) => string;
  messagesProgress: (completed: number, total: number) => string;
  genericError: string;
  errors: Record<string, string>;
}>;

export function resolveStartupLocale(language?: string | null): StartupLocale {
  const value = (language ?? (typeof navigator === "undefined" ? "en" : navigator.language)).toLowerCase();
  return value.startsWith("pt") ? "pt-BR" : "en";
}

export function startupCopy(language?: string | null) {
  return copy[resolveStartupLocale(language)];
}

export function startupStageCopy(stage: StartupStage, language?: string | null) {
  return startupCopy(language).statuses[stage];
}

export function startupIssueCopy(code?: string | null, language?: string | null) {
  const strings = startupCopy(language);
  return code ? strings.errors[code] ?? strings.genericError : strings.genericError;
}
