import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, type PointerEvent } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import teamsIcon from "../../assets/startup/microsoft-teams-app-icon.png";
import { StartupExperience } from "./StartupExperience";

import { useAuthStore } from "../../stores/auth.store";

export function AuthScreen() {
  const { t } = useLocale();
  const canSignIn = useAuthStore((state) => state.canSignIn);
  const signingIn = useAuthStore((state) => state.signingIn);
  const issue = useAuthStore((state) => state.issue);
  const initialize = useAuthStore((state) => state.initialize);
  const startSignIn = useAuthStore((state) => state.startSignIn);

  useEffect(() => { void initialize(); }, [initialize]);

  const moveWindow = (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || !isTauri()) return;
    if (event.target instanceof Element && event.target.closest("button, a, input, [role='button']")) return;
    void getCurrentWindow().startDragging().catch(() => {});
  };
  const closeWindow = () => {
    if (isTauri()) void getCurrentWindow().close().catch(() => {});
  };


  return (
    <div className="flex h-full min-h-0 w-full min-w-0 flex-col overflow-hidden rounded-2xl border border-line bg-startup-canvas text-startup-ink shadow-[0_18px_48px_rgb(0_0_0_/_24%)]">
      <header
        className="relative z-10 flex h-11 min-h-11 select-none items-center justify-between gap-3 border-b border-line bg-[var(--startup-header)] py-0 pr-3.5 pl-[88px] cursor-grab active:cursor-grabbing max-[680px]:pl-[72px]"
        onPointerDown={moveWindow}
      >
        <div className="flex min-w-0 items-center gap-2 whitespace-nowrap text-xs font-medium tracking-[.01em] text-muted">
          <img className="size-[16px] shrink-0 object-contain" src={teamsIcon} alt="" aria-hidden="true" draggable={false} />
          <span>SuperiorTeams · {t("startup.provider")}</span>
        </div>
        <button
          className="inline-flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent p-0 text-muted transition-colors duration-150 hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright motion-reduce:transition-none"
          type="button"
          aria-label={t("startup.dismiss")}
          title={t("startup.dismiss")}
          onClick={closeWindow}
        >
          <svg viewBox="0 0 16 16" className="size-4" fill="none" aria-hidden="true">
            <path d="m4 4 8 8M12 4l-8 8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
          </svg>
        </button>
      </header>
      <div className="min-h-0 flex-1">
        <StartupExperience
          mode="connect"
          busy={signingIn}
          issueCode={signingIn ? null : issue ? issue.code ?? "unknown" : null}
          actionDisabled={!canSignIn}
          onAction={() => void startSignIn()}
        />
      </div>
    </div>
  );
}
