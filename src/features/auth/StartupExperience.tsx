import { useLocale } from "../../i18n/LocaleProvider";
import type { MessageId } from "../../i18n/messages";
import type { StartupStage } from "./startup-types";
import { ArrowClockwiseRegular, ArrowRightRegular, SpinnerIosRegular } from "@fluentui/react-icons";
import teamsIcon from "../../assets/startup/microsoft-teams-app-icon.png";

export type { StartupStage };

export type StartupProgress = {
  status: "started" | "progress" | "ready" | "degraded";
  stage?: StartupStage;
  phase?: "catalog" | "messages";
  catalogPages?: number;
  completed?: number;
  total?: number;
  issueCode?: string;
};

type StartupExperienceProps = {
  mode: "splash" | "connect" | "reauth" | "preparing";
  progress?: StartupProgress;
  issueCode?: string | null;
  busy?: boolean;
  actionLabel?: string;
  actionDisabled?: boolean;
  onAction?: () => void;
};

export function StartupExperience({
  mode,
  progress,
  issueCode,
  busy = false,
  actionLabel,
  actionDisabled = false,
  onAction,
}: StartupExperienceProps) {
  const { t } = useLocale();

  const connecting = mode === "connect" || mode === "reauth";
  const resolvedIssueCode = issueCode ?? progress?.issueCode ?? null;
  const error = Boolean(resolvedIssueCode) || progress?.status === "degraded";
  const title = mode === "reauth" ? t("startup.reauthTitle") : mode === "connect" ? t("startup.connectTitle") : "SuperiorTeams";
  const message = error ? startupIssueCopy(t, resolvedIssueCode) : formatProgress(t, progress);
  const buttonText = actionLabel ?? (connecting ? t("startup.signIn") : t("startup.retry"));
  const showAction = Boolean(onAction) && (connecting || error);
  const showProgress = !connecting && !error;

  return (
    <main
      className="relative flex h-full min-h-0 w-full items-center justify-center overflow-hidden rounded-[inherit] bg-[radial-gradient(ellipse_at_50%_43%,var(--startup-glow),transparent_52%),linear-gradient(145deg,var(--startup-canvas),var(--startup-canvas-2))] px-6 py-7 text-startup-ink"
      aria-busy={busy || showProgress}
    >
      <div className="pointer-events-none absolute left-1/2 top-[42%] size-[230px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-[radial-gradient(circle,var(--startup-glow),transparent_68%)]" aria-hidden="true" />
      <section className="relative z-10 flex w-full max-w-[380px] flex-col items-center text-center motion-safe:animate-startup-fade-in" aria-labelledby="startup-title">
        <img
          className="size-[76px] shrink-0 object-contain drop-shadow-[0_10px_26px_var(--startup-icon-shadow)] motion-safe:animate-startup-logo motion-reduce:animate-none"
          src={teamsIcon}
          alt="Microsoft Teams"
          draggable={false}
        />
        {connecting ? (
          <p className="mt-5 text-[29px] leading-none font-semibold tracking-[-0.055em] text-startup-ink motion-safe:animate-startup-copy motion-reduce:animate-none">SuperiorTeams</p>
        ) : (
          <h1 id="startup-title" className="mt-5 text-[29px] leading-none font-semibold tracking-[-0.055em] text-startup-ink motion-safe:animate-startup-copy motion-reduce:animate-none">SuperiorTeams</h1>
        )}
        {connecting ? (
          <div className="mt-4">
            <h1 id="startup-title" className="text-[15px] font-semibold tracking-[-0.015em] text-startup-ink">{title}</h1>
            <p className="mx-auto mt-2 max-w-[310px] text-[12px] leading-[1.55] text-startup-muted">{mode === "reauth" ? t("startup.reauthBody") : t("startup.connectBody")}</p>
          </div>
        ) : (
          <p className="mt-2 text-[12px] leading-5 text-startup-muted motion-safe:animate-startup-copy motion-reduce:animate-none">{t("startup.tagline")}</p>
        )}

        {!connecting && <div className="mt-9 flex h-[38px] w-full max-w-[276px] items-center justify-center">
          {showProgress ? (
            <div className="w-full">
              <div
                className="h-[5px] w-full overflow-hidden rounded-full bg-startup-track"
                role="progressbar"
                aria-label={message}
                aria-valuetext={message}
              >
                <span className="block h-full w-[34%] rounded-full bg-gradient-to-r from-startup-brand-soft to-startup-brand motion-safe:animate-startup-progress motion-reduce:animate-none" />
              </div>
              <p key={message} className="mt-3 min-h-[18px] text-[11px] leading-[18px] text-startup-muted motion-safe:animate-startup-status motion-reduce:animate-none" role="status" aria-live="polite" aria-atomic="true">{message}</p>
            </div>
          ) : error ? (
            <p className="max-w-[320px] text-[12px] leading-[18px] text-startup-danger" role="alert">{message}</p>
          ) : (
            <p className="text-[11px] leading-[18px] text-startup-muted" role="status">{message}</p>
          )}
        </div>}

        {connecting && (busy || error) && (
          <div className="mt-5 flex min-h-5 items-center justify-center" role={error ? "alert" : "status"} aria-live={error ? "assertive" : "polite"} aria-atomic="true">
            {error ? (
              <p className="max-w-[320px] text-[12px] leading-[18px] text-startup-danger">{message}</p>
            ) : (
              <p className="flex items-center gap-2 text-[11px] leading-[18px] text-startup-muted">
                <SpinnerIosRegular fontSize={24} className="size-3.5 animate-spin motion-reduce:animate-none" aria-hidden="true" />
                {t("startup.signingIn")}
              </p>
            )}
          </div>
        )}

        {showAction && (
          <button
            type="button"
            className="mt-4 inline-flex min-h-10 min-w-[220px] cursor-pointer items-center justify-center gap-2 rounded-lg border border-transparent bg-startup-brand px-5 text-[12px] font-semibold text-startup-on-brand shadow-[0_7px_18px_var(--startup-button-shadow)] transition-[transform,background-color,box-shadow] duration-200 hover:-translate-y-px hover:bg-startup-brand-hover hover:shadow-[0_9px_22px_var(--startup-button-shadow)] focus-visible:outline-2 focus-visible:outline-offset-3 focus-visible:outline-startup-focus disabled:cursor-wait disabled:opacity-65 motion-reduce:transform-none motion-reduce:transition-none"
            onClick={onAction}
            disabled={actionDisabled || busy}
          >
            {busy ? <SpinnerIosRegular fontSize={24} className="size-4 animate-spin motion-reduce:animate-none" aria-hidden="true" /> : error ? <ArrowClockwiseRegular fontSize={24} className="size-4" aria-hidden="true" /> : null}
            <span>{busy ? t("startup.signingIn") : buttonText}</span>
            {!busy && !error && <ArrowRightRegular fontSize={24} className="size-4" aria-hidden="true" />}
          </button>
        )}

        <div className="mt-8 inline-flex items-center gap-2 text-[10px] tracking-[.01em] text-startup-footnote">
          <span className="size-1.5 rounded-full bg-startup-brand" aria-hidden="true" />
          <span>{t("startup.provider")}</span>
        </div>
      </section>
    </main>
  );
}

function startupStageCopy(t: (id: MessageId, values?: Record<string, string | number | Date | boolean | null | undefined>) => string, stage: StartupStage) {
  return t(`startup.statuses.${stage}` as MessageId);
}
function startupIssueCopy(t: (id: MessageId, values?: Record<string, string | number | Date | boolean | null | undefined>) => string, code?: string | null) {
  return code ? t(`startup.errors.${code}` as MessageId) : t("startup.genericError");
}

function formatProgress(t: (id: MessageId, values?: Record<string, string | number | Date | boolean | null | undefined>) => string, progress?: StartupProgress) {
  if (!progress) return startupStageCopy(t, "restoring-session");
  if (progress.status === "degraded") return startupIssueCopy(t, progress.issueCode);
  if (progress.status === "ready") return startupStageCopy(t, "preparing-window");
  if (progress.phase === "catalog") {
    return progress.catalogPages && progress.catalogPages > 1
      ? t("startup.pages", { n: progress.catalogPages })
      : startupStageCopy(t, "syncing-catalog");
  }
  if (progress.phase === "messages") {
    return progress.total
      ? t("startup.messagesProgress", { n: progress.completed ?? 0, total: progress.total })
      : startupStageCopy(t, "opening-saved-chats");
  }
  return startupStageCopy(t, progress.stage ?? "restoring-session");
}
