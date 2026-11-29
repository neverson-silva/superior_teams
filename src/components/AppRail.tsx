import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { useLocale } from "../i18n/LocaleProvider";
import { AppNavigationIcon, type AppNavigationGlyph } from "./AppNavigationIcon";

type Destination = "chat" | "teams" | "calendar" | "settings";
type RailItem = {
  id: string;
  label: string;
  glyph: AppNavigationGlyph;
  destination?: Destination;
  url?: string;
};

const footerButton = "relative z-[1] flex h-[42px] w-[52px] items-center justify-center rounded-[9px] border-0 bg-transparent transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12";

export function AppRail({
  active,
  onNavigate,
}: {
  active: Destination;
  onNavigate: (destination: Destination) => void;
}) {
  const { t } = useLocale();
  const [serviceIssue, setServiceIssue] = useState("");
  const main: RailItem[] = [
    { id: "engage", label: "Viva Engage", glyph: "community", url: "https://engage.cloud.microsoft/" },
    { id: "activity", label: t("app-rail.activity"), glyph: "activity" },
    { id: "teams", label: t("app-rail.teams"), glyph: "teams", destination: "teams" },
    { id: "calendar", label: t("app-rail.calendar"), glyph: "calendar", destination: "calendar" },
    { id: "chat", label: t("app-rail.chat"), glyph: "chat", destination: "chat" },
    { id: "calls", label: t("app-rail.calls"), glyph: "calls" },
    { id: "onedrive", label: "OneDrive", glyph: "cloud", url: "https://onedrive.cloud.microsoft/" },
  ];
  const index = main.findIndex(({ destination }) => destination === active);
  const mobileIndex = main.filter(({ destination }) => destination).findIndex(({ destination }) => destination === active);
  const verticalOffset = index < 0 ? -100 : index * 50;
  const horizontalOffset = mobileIndex * 100;

  function activate({ destination, label, url }: RailItem) {
    setServiceIssue("");
    if (destination) onNavigate(destination);
    if (url) {
      void invoke("open_external_url", { url })
        .catch(() => setServiceIssue(t("app-rail.openServiceFailed", { service: label })));
    }
  }

  return (
    <nav className="relative flex min-h-0 w-[60px] shrink-0 flex-col items-center justify-between border-r border-line bg-[var(--app-rail-material)] px-1 py-3 pb-2 group-data-[native-window-material=true]/app:bg-[color-mix(in_srgb,var(--app-rail-material)_90%,transparent)] group-data-[native-window-material=true]/app:[-webkit-backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[border-bottom-left-radius:12px] max-[900px]:w-[56px] max-[900px]:px-1 max-[680px]:fixed max-[680px]:bottom-0 max-[680px]:left-0 max-[680px]:right-0 max-[680px]:z-10 max-[680px]:h-14 max-[680px]:w-full max-[680px]:flex-row max-[680px]:border-r-0 max-[680px]:border-t max-[680px]:border-line max-[680px]:px-1 max-[680px]:py-[3px]" aria-label={t("app-rail.navigation")}>
      <div className="relative isolate flex w-full flex-col items-center gap-1 max-[680px]:grid max-[680px]:w-auto max-[680px]:flex-1 max-[680px]:grid-cols-3 max-[680px]:items-center max-[680px]:gap-0">
        <div className="pointer-events-none absolute left-0 top-0 z-0 h-[46px] w-[52px] rounded-[9px] bg-rail-items-before-background transition-transform duration-[380ms] ease-out motion-reduce:transition-none max-[900px]:w-12 max-[680px]:hidden" style={{ transform: `translateY(${verticalOffset}px)` }} aria-hidden="true" />
        <div className="pointer-events-none absolute -left-[5px] top-[7px] z-0 h-8 w-[3px] rounded-r bg-brand transition-transform duration-[380ms] motion-reduce:transition-none max-[900px]:-left-1 max-[680px]:hidden" style={{ transform: `translateY(${verticalOffset}px)` }} aria-hidden="true" />
        <div className="pointer-events-none absolute left-0 top-0 z-0 hidden h-12 w-1/3 rounded-[9px] bg-rail-items-before-background transition-transform duration-[380ms] ease-out motion-reduce:transition-none max-[680px]:block" style={{ transform: `translateX(${horizontalOffset}%)` }} aria-hidden="true" />
        {main.map((item) => {
          const { id, label, glyph, destination, url } = item;
          const isActive = destination === active;
          const actionLabel = url ? t("app-rail.openService", { service: label }) : label;
          return (
            <button
              key={id}
              className={`relative z-[1] flex h-[46px] w-[52px] items-center justify-center rounded-[9px] border-0 bg-transparent transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12 max-[680px]:h-12 max-[680px]:w-full ${isActive ? "text-brand-bright" : "text-muted"} ${destination ? "" : "max-[680px]:hidden"}`}
              onClick={() => activate(item)}
              aria-current={isActive ? "page" : undefined}
              aria-label={actionLabel}
              title={actionLabel}
              type="button"
            >
              <AppNavigationIcon glyph={isActive && id === "chat" ? "chatSelected" : glyph} />
              {id === "activity" && <i className="absolute right-3 top-[10px] h-[7px] w-[7px] rounded-full bg-rail-notice-background" />}
              {id === "chat" && <b className="absolute right-[5px] top-1 grid h-4 w-4 place-items-center rounded-full bg-brand text-[9px] text-text-on-accent">3</b>}
            </button>
          );
        })}
      </div>
      <div className="flex w-full flex-col items-center gap-1 max-[680px]:hidden">
        <button type="button" className={`${footerButton} text-muted`} aria-label={t("app-rail.apps")} title={t("app-rail.apps")}><AppNavigationIcon glyph="apps" /></button>
        <button
          className={`${footerButton} ${active === "settings" ? "text-brand-bright" : "text-muted"}`}
          aria-label={t("app-rail.settings")}
          aria-current={active === "settings" ? "page" : undefined}
          title={t("app-rail.settings")}
          type="button"
          onClick={() => onNavigate("settings")}
        ><AppNavigationIcon glyph="settings" /></button>
      </div>
      {serviceIssue && <span className="absolute bottom-3 left-full z-20 ml-2 w-48 rounded-md border border-line bg-surface-2 px-3 py-2 text-xs text-app-text shadow-md" role="alert">{serviceIssue}</span>}
    </nav>
  );
}
