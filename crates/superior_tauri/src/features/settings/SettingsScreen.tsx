import { useLocale } from "../../i18n/LocaleProvider";
import { useState } from "react";
import {
  ArrowClockwiseRegular,
  DesktopToolboxRegular,
  ShieldCheckmarkRegular,
  SpinnerIosRegular,
  WeatherMoonRegular,
} from "@fluentui/react-icons";
import { useTheme } from "../../components/ThemeProvider";
import { useAuthStore } from "../../stores/auth.store";
import { useAppStore } from "../../stores/app.store";
import { LOCALE_LABELS, SUPPORTED_LOCALES } from "../../i18n/locale";

export function SettingsScreen() {
  const { t, preference: localePreference, setLocale, useSystemLocale } = useLocale();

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
    ? t("settings.connected")
    : authStatus === "needs-attention"
      ? t("settings.needsSignIn")
      : authStatus === "checking"
        ? t("settings.checking")
        : t("settings.disconnected");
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
        ? t("settings.sessionValidated")
        : useAuthStore.getState().issue?.message ?? t("settings.sessionNotConnected"));
    } catch {
      setFeedback(t("settings.verifyFailed"));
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
        ? t("settings.signInValidated")
        : useAuthStore.getState().issue?.message ?? t("settings.signInPrompt"));
    } catch {
      setFeedback(t("settings.signInFallback"));
    } finally {
      setIsWorking(false);
    }
  }

  return (
    <section className="flex h-full min-h-0 flex-col overflow-auto bg-surface-0 text-app-text" aria-labelledby="settings-title">
      <header className="flex shrink-0 items-center border-b border-line px-6 py-5">
        <div>
          <h1 id="settings-title" className="text-xl font-semibold">{t("settings.settings")}</h1>
          <p className="mt-1 text-sm text-muted">{t("settings.subtitle")}</p>
        </div>
      </header>

      <div className="mx-auto flex w-full max-w-4xl flex-col gap-5 p-6">
        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-language-title">
          <div className="flex flex-wrap items-center gap-5">
            <div className="min-w-0 flex-1">
              <h2 id="settings-language-title" className="text-base font-semibold">{t("settings.language")}</h2>
              <p className="mt-1 text-sm text-muted">{t("settings.languageHelp")}</p>
            </div>
            <select className="min-h-10 min-w-56 cursor-pointer rounded-lg border border-line bg-surface-2 px-3 text-sm text-app-text outline-none focus-visible:ring-2 focus-visible:ring-brand-bright"
              value={localePreference.mode === "system" ? "system" : localePreference.locale}
              onChange={(event) => event.currentTarget.value === "system" ? useSystemLocale() : setLocale(event.currentTarget.value as (typeof SUPPORTED_LOCALES)[number])}
              aria-label={t("settings.language")}>
              <option value="system">{t("settings.systemLanguage")}</option>
              {SUPPORTED_LOCALES.map((item) => <option key={item} value={item}>{LOCALE_LABELS[item]}</option>)}
            </select>
          </div>
        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-account-title">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 rounded-lg bg-surface-2 p-2 text-brand-bright"><ShieldCheckmarkRegular fontSize={19} /></span>
            <div className="min-w-0 flex-1">
              <h2 id="settings-account-title" className="text-base font-semibold">{t("settings.account")}</h2>
              <p className="mt-1 text-sm text-muted">{t("settings.accountDescription")}</p>
            </div>
          </div>

          <dl className="mt-5 grid gap-4 border-t border-line pt-4 sm:grid-cols-2">
            <div className="min-w-0">
              <dt className="text-xs font-medium text-muted">{t("settings.sessionState")}</dt>
              <dd className={`mt-1 flex items-center gap-2 text-sm font-semibold ${sessionColor}`}>
                <i className={`h-2 w-2 rounded-full ${authStatus === "authenticated" ? "bg-good" : authStatus === "needs-attention" ? "bg-warning" : "bg-muted"}`} />
                {sessionLabel}
              </dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs font-medium text-muted">{t("settings.microsoftAccount")}</dt>
              <dd className="mt-1 truncate text-sm font-medium" title={profile?.mail ?? profile?.userPrincipalName ?? undefined}>
                {profile?.displayName || profile?.mail || profile?.userPrincipalName || t("settings.identityUnavailable")}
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
              {isWorking ? <SpinnerIosRegular fontSize={15} className="animate-spin" /> : <ArrowClockwiseRegular fontSize={15} />}
              {isWorking ? t("settings.verifying") : t("settings.verify")}
            </button>
            {authStatus === "needs-attention" && <button
              className="inline-flex min-h-9 items-center gap-2 rounded-lg bg-brand px-3 text-sm font-semibold text-text-on-accent transition-colors hover:bg-brand-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60"
              type="button"
              onClick={() => void handleSignIn()}
              disabled={!canSignIn || isWorking}
            ><ShieldCheckmarkRegular fontSize={15} /> {t("settings.signInAgain")}</button>}
          </div>
        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-appearance-title">
          <div className="flex items-start gap-3">
            <span className="mt-0.5 rounded-lg bg-surface-2 p-2 text-brand-bright"><DesktopToolboxRegular fontSize={19} /></span>
            <div>
              <h2 id="settings-appearance-title" className="text-base font-semibold">{t("settings.appearance")}</h2>
          <p className="mt-1 text-sm text-muted">{t("settings.appearanceHelp")}</p>
            </div>
          </div>

          <div className="mt-5 flex items-center gap-3 border-t border-line pt-4">
            <WeatherMoonRegular fontSize={18} className="shrink-0 text-brand-bright" />
            <span className="min-w-0 flex-1"><b className="block text-sm">{t("settings.darkTheme")}</b><small className="text-xs text-muted">{themePreference === "dark" ? t("settings.active") : t("settings.future")}</small></span>
          </div>

        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-chat-title">
          <h2 id="settings-chat-title" className="text-base font-semibold">{t("settings.chatMessages")}</h2>
          <p className="mt-2 text-sm text-muted">{t("settings.chatHelp")}</p>
          <label className="mt-4 flex cursor-pointer items-center gap-3 border-t border-line pt-4">
            <span className="min-w-0 flex-1"><b className="block text-sm">{t("settings.showPreviews")}</b><small className="text-xs text-muted">{t("settings.showPreviewsHelp")}</small></span>
            <input className="size-4 shrink-0 accent-brand" type="checkbox" checked={showChatPreviews} onChange={(event) => setShowChatPreviews(event.currentTarget.checked)} aria-label={t("settings.showPreviews")} />
          </label>
        </section>

        <section className="rounded-xl border border-line bg-surface-1 p-5" aria-labelledby="settings-data-title">
          <h2 id="settings-data-title" className="text-base font-semibold">{t("settings.dataPrivacy")}</h2>
          <p className="mt-2 text-sm leading-6 text-muted">{t("settings.dataPrivacyHelp")}</p>
        </section>
      </div>
    </section>
  );
}
