import { useLocale } from "../../i18n/LocaleProvider";
import { ArrowClockwiseRegular, WifiOffRegular } from "@fluentui/react-icons";
import { useAuthStore } from "../../stores/auth.store";

export function ConnectionBanner({ onRetry }: { onRetry: () => void }) {
  const { t } = useLocale();
  const issue = useAuthStore((state) => state.connectionIssue);
  const retrying = useAuthStore((state) => state.dataRetrying);


  if (!issue) return null;

  const heading = issue.code === "connection_lost" || issue.code === "timeout" || issue.code === "graph_throttled"
    ? t("auth-banner.connection")
    : issue.code === "graph_forbidden"
      ? t("auth-banner.forbidden")
      : t("auth-banner.updateFailed");

  return (
    <section
      className="z-10 flex w-full shrink-0 items-center justify-between gap-4 border-y border-auth-banner-border bg-auth-banner-bg px-3 py-2 text-auth-banner-fg max-md:items-start max-md:gap-2"
      role="alert"
      aria-live="assertive"
    >
      <div className="flex min-w-0 items-center gap-2.5 max-md:items-start">
        <WifiOffRegular className="mt-0.5 shrink-0 text-auth-banner-icon" fontSize={18} aria-hidden="true" />
        <div className="flex min-w-0 flex-col gap-0.5 text-sm leading-snug">
          <span>{heading}</span>
          <small className="text-xs text-auth-banner-muted">{issue.message}</small>
        </div>
      </div>
      <button
        className="inline-flex min-h-9 shrink-0 items-center gap-2 rounded-md border border-auth-banner-button-border bg-auth-banner-button-bg px-4 text-sm font-semibold text-auth-banner-button-fg transition-colors hover:bg-auth-banner-button-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-auth-banner-focus disabled:cursor-wait disabled:opacity-60 max-md:self-center"
        type="button"
        disabled={retrying}
        onClick={onRetry}
      >
        <ArrowClockwiseRegular className={retrying ? "animate-spin" : ""} fontSize={15} aria-hidden="true" />
        {retrying ? t("auth-banner.syncing") : t("auth-banner.retry")}
      </button>
    </section>
  );
}
