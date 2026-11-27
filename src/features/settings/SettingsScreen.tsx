import { useState } from "react";
import { LoaderCircle, MonitorCog, Moon, RefreshCw, ShieldCheck } from "lucide-react";
import { useTheme } from "../../components/ThemeProvider";
import { useAuthStore } from "../../stores/auth.store";
import { useAppStore } from "../../stores/app.store";

export function SettingsScreen() {
  const { theme: themePreference } = useTheme();
  const showChatPreviews = useAppStore((state) => state.showChatPreviews);
  const setShowChatPreviews = useAppStore((state) => state.setShowChatPreviews);
  const authStatus = useAuthStore((state) => state.status);
  const authIssue = useAuthStore((state) => state.issue);
  const canSignIn = useAuthStore((state) => state.canSignIn);
  const profile = useAuthStore((state) => state.currentUserProfile);
  const verifySession = useAuthStore((state) => state.verifySession);
  const startSignIn = useAuthStore((state) => state.startSignIn);
  const [isWorking, setIsWorking] = useState(false);
  const [feedback, setFeedback] = useState("");

  const sessionLabel = authStatus === "authenticated"
    ? "Sessão ativa"
    : authStatus === "needs-attention"
      ? "Precisa entrar novamente"
      : authStatus === "checking"
        ? "Verificando sessão"
        : "Desconectado";
  const sessionColor = authStatus === "authenticated"
    ? "text-good"
    : authStatus === "needs-attention"
      ? "text-warning"
      : "text-muted";

  async function handleVerifySession() {
    setIsWorking(true);
    setFeedback("");
    try {
      const result = await verifySession();
      setFeedback(result?.authenticated
        ? "A sessão do Teams foi validada agora."
        : useAuthStore.getState().issue?.message ?? "A sessão do Teams não está conectada.");
    } finally {
      setIsWorking(false);
    }
  }

  async function handleSignIn() {
    setIsWorking(true);
    setFeedback("");
    try {
      const signedIn = await startSignIn();
      setFeedback(signedIn
        ? "A sessão do Teams foi validada."
        : useAuthStore.getState().issue?.message ?? "Conclua a entrada no navegador do Teams e tente novamente.");
    } finally {
      setIsWorking(false);
    }
  }

  return (
    <section className="flex h-full min-h-0 flex-col overflow-auto bg-surface-0 text-app-text" aria-labelledby="settings-title">
      <header className="flex shrink-0 items-center border-b border-line px-6 py-5">
        <div>
          <h1 id="settings-title" className="text-xl font-semibold">Configurações</h1>
          <p className="mt-1 text-sm text-muted">Conta e preferências do SuperiorTeams</p>
        </div>
      </header>

      <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 p-6">
        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-account-title">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 rounded-lg bg-surface-2 p-2 text-brand-bright"><ShieldCheck size={19} /></span>
            <div className="min-w-0 flex-1">
              <h2 id="settings-account-title" className="text-base font-semibold">Conta e conexão</h2>
              <p className="mt-1 text-sm text-muted">A sessão Microsoft usa o fluxo por código e fica protegida pelo cofre de credenciais do sistema.</p>
            </div>
          </div>

          <dl className="mt-5 grid gap-4 border-t border-line pt-4 sm:grid-cols-2">
            <div className="min-w-0">
              <dt className="text-xs font-medium text-muted">Estado da sessão</dt>
              <dd className={`mt-1 flex items-center gap-2 text-sm font-semibold ${sessionColor}`}>
                <i className={`h-2 w-2 rounded-full ${authStatus === "authenticated" ? "bg-good" : authStatus === "needs-attention" ? "bg-warning" : "bg-muted"}`} />
                {sessionLabel}
              </dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs font-medium text-muted">Conta Microsoft</dt>
              <dd className="mt-1 truncate text-sm font-medium" title={profile?.mail ?? profile?.userPrincipalName ?? undefined}>
                {profile?.displayName || profile?.mail || profile?.userPrincipalName || "Identidade não disponível"}
              </dd>
              {profile?.displayName && (profile.mail || profile.userPrincipalName) && (
                <dd className="mt-0.5 truncate text-xs text-muted">{profile.mail || profile.userPrincipalName}</dd>
              )}
            </div>
          </dl>

          {authIssue && <p className="mt-4 rounded-lg border border-warning/30 bg-warning/10 px-3 py-2 text-sm text-warning" role="status">{authIssue.message}</p>}
          {feedback && <p className="mt-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-app-text" role="status" aria-live="polite">{feedback}</p>}

          <div className="mt-4 flex flex-wrap gap-2">
            <button
              className="inline-flex min-h-9 items-center gap-2 rounded-lg border border-line bg-surface-2 px-3 text-sm font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60"
              type="button"
              onClick={() => void handleVerifySession()}
              disabled={isWorking}
            >
              {isWorking ? <LoaderCircle size={15} className="animate-spin" /> : <RefreshCw size={15} />}
              {isWorking ? "Verificando…" : "Verificar sessão"}
            </button>
            {authStatus === "needs-attention" && <button
              className="inline-flex min-h-9 items-center gap-2 rounded-lg bg-brand px-3 text-sm font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60"
              type="button"
              onClick={() => void handleSignIn()}
              disabled={!canSignIn || isWorking}
            ><ShieldCheck size={15} /> Entrar novamente</button>}
          </div>
        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-appearance-title">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 rounded-lg bg-surface-2 p-2 text-brand-bright"><MonitorCog size={19} /></span>
            <div>
              <h2 id="settings-appearance-title" className="text-base font-semibold">Aparência</h2>
          <p className="mt-1 text-sm text-muted">O modo escuro é o tema padrão. A estrutura de tokens também prevê o tema claro para uma implementação futura.</p>
            </div>
          </div>

          <div className="mt-5 flex items-center gap-3 border-t border-line pt-4">
            <Moon size={18} className="shrink-0 text-brand-bright" />
            <span className="min-w-0 flex-1"><b className="block text-sm">Tema escuro</b><small className="text-xs text-muted">{themePreference === "dark" ? "Ativo" : "Estruturado; seletor ainda indisponível"}</small></span>
          </div>

        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-chat-title">
          <h2 id="settings-chat-title" className="text-base font-semibold">Chat e mensagens</h2>
          <p className="mt-2 text-sm text-muted">Escolha se a lista de conversas deve exibir o conteúdo da mensagem mais recente.</p>
          <label className="mt-4 flex cursor-pointer items-center gap-3 border-t border-line pt-4">
            <span className="min-w-0 flex-1"><b className="block text-sm">Mostrar prévia das mensagens</b><small className="text-xs text-muted">Quando desligada, oculta o remetente e o texto da prévia em conversas, Favoritos e seções.</small></span>
            <input className="size-4 shrink-0 accent-brand" type="checkbox" checked={showChatPreviews} onChange={(event) => setShowChatPreviews(event.currentTarget.checked)} aria-label="Mostrar prévia das mensagens na lista de conversas" />
          </label>
        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-data-title">
          <h2 id="settings-data-title" className="text-base font-semibold">Dados e privacidade</h2>
          <p className="mt-2 text-sm leading-6 text-muted">
            O app mantém o histórico de mensagens no armazenamento local do dispositivo. A sessão Microsoft permanece no perfil de navegador Teams; o SuperiorTeams não copia tokens para as preferências do app.
          </p>
        </section>
      </div>
    </section>
  );
}
