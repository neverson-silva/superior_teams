import { useLocale } from "../../i18n/LocaleProvider";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { DismissCircleRegular, SpinnerIosRegular } from "@fluentui/react-icons";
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
  const { t } = useLocale();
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
          setActionError(useAuthStore.getState().issue?.message ?? t("auth-banner.validateSession"));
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
            ?? t("auth-banner.syncAgain"),
        );
      }
    } catch {
      setActionError(t("auth-banner.signInError"));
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
        <DismissCircleRegular className="mt-0.5 shrink-0 text-warning" fontSize={18} aria-hidden="true" />
        <div className="flex min-w-0 flex-col gap-0.5 text-sm leading-snug">
          <span>{needsTeamsAccess
            ? t("auth-banner.needsTeamsAccess")
            : t("auth-banner.sessionExpired")}</span>
          {issue?.message && <small className="text-xs opacity-80">{issue.message}</small>}
          {actionPhase === "sign-in" && <small className="text-xs opacity-80">{t("auth-banner.waitingBrowser")}</small>}
          {actionPhase === "sync" && <small className="text-xs opacity-80">{t("auth-banner.loadingChats")}</small>}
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
          ? <SpinnerIosRegular className="mx-auto animate-spin" fontSize={17} aria-label={actionPhase === "sync" ? t("auth-banner.loadingChats") : t("auth-banner.verifying")} />
          : showSignIn ? t("auth-banner.signIn") : t("auth-banner.retry")}
      </button>
    </section>
  );
}
