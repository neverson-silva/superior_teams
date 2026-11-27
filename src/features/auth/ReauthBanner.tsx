import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CircleX, LoaderCircle } from "lucide-react";
import { useState } from "react";
import { isReauthenticationIssue, useAuthStore } from "../../stores/auth.store";

function waitForRetryResult() {
  return new Promise<boolean>((resolve) => {
    let unsubscribe = () => {};
    unsubscribe = useAuthStore.subscribe((state) => {
      if (state.dataRetrying) return;
      unsubscribe();
      resolve(state.dataRetryResult === "success");
    });
  });
}

async function focusAppWindow() {
  if (!isTauri()) return;
  try {
    await getCurrentWindow().setFocus();
  } catch { /* Focus is best-effort across desktop window managers. */ }
}

export function ReauthBanner({
  onRetry,
}: {
  onRetry: () => void;
}) {
  const status = useAuthStore((state) => state.status);
  const canSignIn = useAuthStore((state) => state.canSignIn);
  const issue = useAuthStore((state) => state.issue);
  const startSignIn = useAuthStore((state) => state.startSignIn);
  const [actionPhase, setActionPhase] = useState<"sign-in" | "sync" | null>(null);
  const [actionError, setActionError] = useState("");

  const requiresSignIn = status !== "authenticated" || isReauthenticationIssue(issue);
  if (!requiresSignIn && !actionPhase && !actionError) return null;

  const enterAgain = async () => {
    setActionPhase("sign-in");
    setActionError("");
    try {
      const authState = useAuthStore.getState();
      if (authState.status !== "authenticated" || isReauthenticationIssue(authState.issue)) {
        const sessionVerified = await startSignIn();
        if (!sessionVerified) {
          setActionError(useAuthStore.getState().issue?.message ?? "Não foi possível validar a sessão do Teams.");
          return;
        }
      }

      setActionPhase("sync");
      const retryResult = waitForRetryResult();
      onRetry();
      const conversationsLoaded = await retryResult;
      await focusAppWindow();
      if (!conversationsLoaded) {
        setActionError(
          useAuthStore.getState().dataRetryMessage
            ?? useAuthStore.getState().issue?.message
            ?? "A sessão foi confirmada, mas as conversas ainda não carregaram. Tente sincronizar novamente.",
        );
      }
    } catch {
      setActionError("Não foi possível iniciar a entrada Microsoft. Tente novamente.");
    } finally {
      setActionPhase(null);
    }
  };

  const busy = actionPhase !== null;
  const connected = status === "authenticated";
  const showSignIn = requiresSignIn;
  const needsTeamsAccess = issue?.code === "teams_scope_unavailable";

  return (
    <section
      className="z-10 flex w-full shrink-0 items-center justify-between gap-4 border-y border-warning/30 bg-warning/10 px-3 py-2 text-warning max-md:items-start max-md:gap-2"
      role="alert"
      aria-live="assertive"
    >
      <div className="flex min-w-0 items-center gap-2.5 max-md:items-start">
        <CircleX className="mt-0.5 shrink-0 text-warning" size={18} aria-hidden="true" />
        <div className="flex min-w-0 flex-col gap-0.5 text-sm leading-snug">
          <span>{needsTeamsAccess
            ? "A conta não concedeu o acesso necessário ao Teams. Entre novamente para autorizar o acesso."
            : "A sessão Microsoft precisa ser renovada para continuar carregando conversas. Entre novamente para autorizar o acesso."}</span>
          {issue?.message && <small className="text-xs opacity-80">{issue.message}</small>}
          {actionPhase === "sign-in" && <small className="text-xs opacity-80">Aguardando a confirmação no navegador padrão…</small>}
          {actionPhase === "sync" && <small className="text-xs opacity-80">Sessão confirmada. Carregando as conversas…</small>}
          {actionError && <small className="text-xs opacity-90">{actionError}</small>}
        </div>
      </div>
      <button
        className="min-h-9 shrink-0 rounded-md border border-warning/40 bg-surface-2 px-4 text-sm font-semibold text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-warning disabled:cursor-wait disabled:opacity-60 max-md:self-center"
        type="button"
        disabled={(!connected && !canSignIn) || busy}
        onClick={() => void enterAgain()}
      >
        {busy
          ? <LoaderCircle className="mx-auto animate-spin" size={17} aria-label={actionPhase === "sync" ? "Carregando conversas" : "Verificando sessão"} />
          : showSignIn ? "Entrar" : "Tentar sincronizar"}
      </button>
    </section>
  );
}
