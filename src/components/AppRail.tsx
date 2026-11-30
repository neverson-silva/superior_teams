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

const selectedGlyphs: Record<Destination, AppNavigationGlyph> = {
  chat: "chatSelected",
  teams: "teamsSelected",
  calendar: "calendarSelected",
  settings: "settingsSelected",
};

const footerButton = "relative z-[1] flex h-11 w-full items-center justify-center rounded-md border-0 bg-transparent text-rail-icon transition-colors duration-150 hover:bg-rail-link-hover-background hover:text-app-text active:bg-brand-wash focus-visible:outline-2 focus-visible:outline-offset-[-3px] focus-visible:outline-brand-bright";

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
    { id: "engage", label: "Viva Engage", glyph: "engage", url: "https://engage.cloud.microsoft/" },
    { id: "activity", label: t("app-rail.activity"), glyph: "activity" },
    { id: "teams", label: t("app-rail.teams"), glyph: "teams", destination: "teams" },
    { id: "calendar", label: t("app-rail.calendar"), glyph: "calendar", destination: "calendar" },
    { id: "chat", label: t("app-rail.chat"), glyph: "chat", destination: "chat" },
    { id: "calls", label: t("app-rail.calls"), glyph: "calls" },
    { id: "onedrive", label: "OneDrive", glyph: "cloud", url: "https://onedrive.cloud.microsoft/" },
  ];
  function activate({ destination, label, url }: RailItem) {
    setServiceIssue("");
    if (destination) onNavigate(destination);
    if (url) {
      void invoke("open_external_url", { url })
        .catch(() => setServiceIssue(t("app-rail.openServiceFailed", { service: label })));
    }
  }

  return (
    <nav className="relative flex min-h-0 w-[67px] shrink-0 flex-col items-center justify-between border-r border-line bg-app-rail-material py-3 pb-2 group-data-[native-window-material=true]/app:bg-[color-mix(in_srgb,var(--app-rail-material)_90%,transparent)] group-data-[native-window-material=true]/app:[-webkit-backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[border-bottom-left-radius:12px] max-[900px]:w-[56px] max-[680px]:fixed max-[680px]:bottom-0 max-[680px]:left-0 max-[680px]:right-0 max-[680px]:z-10 max-[680px]:h-14 max-[680px]:w-full max-[680px]:flex-row max-[680px]:border-r-0 max-[680px]:border-t max-[680px]:border-line max-[680px]:px-1 max-[680px]:py-[3px]" aria-label={t("app-rail.navigation")}>
      <div className="relative isolate flex w-full flex-col items-center gap-0 max-[680px]:grid max-[680px]:w-auto max-[680px]:flex-1 max-[680px]:grid-cols-3 max-[680px]:items-center max-[680px]:gap-0">
        {main.map((item) => {
          const { id, label, glyph, destination, url } = item;
          const isActive = destination === active;
          const actionLabel = url ? t("app-rail.openService", { service: label }) : label;
          return (
            <button
              key={id}
              className={`relative z-[1] flex h-11 w-full items-center justify-center rounded-md border-0 bg-transparent text-rail-icon transition-colors duration-150 hover:bg-rail-link-hover-background hover:text-app-text active:bg-brand-wash focus-visible:outline-2 focus-visible:outline-offset-[-3px] focus-visible:outline-brand-bright max-[680px]:h-12 ${isActive ? "text-brand-bright" : ""} ${destination ? "" : "max-[680px]:hidden"}`}
              onClick={() => activate(item)}
              aria-current={isActive ? "page" : undefined}
              aria-label={actionLabel}
              title={actionLabel}
              type="button"
            >
              <AppNavigationIcon glyph={isActive && destination ? selectedGlyphs[destination] : glyph} />
              {isActive && <span className="pointer-events-none absolute left-0 top-1/2 h-9 w-0.5 -translate-y-1/2 rounded-r-full bg-brand transition-[height,width] duration-150 motion-reduce:transition-none max-[680px]:left-1/2 max-[680px]:top-0 max-[680px]:h-0.5 max-[680px]:w-9 max-[680px]:-translate-x-1/2 max-[680px]:translate-y-0" aria-hidden="true" />}
              {id === "activity" && <i className="absolute right-5 top-[10px] h-[7px] w-[7px] rounded-full bg-rail-notice-background" />}
              {id === "chat" && <b className="absolute right-[5px] top-1 grid h-4 w-4 place-items-center rounded-full bg-brand text-[9px] text-text-on-accent">3</b>}
            </button>
          );
        })}
      </div>
      <div className="flex w-full flex-col items-center gap-0 max-[680px]:hidden">
        <button type="button" className={footerButton} aria-label={t("app-rail.apps")} title={t("app-rail.apps")}><AppNavigationIcon glyph="apps" /></button>
        <button
          className={`${footerButton} ${active === "settings" ? "text-brand-bright" : ""}`}
          aria-label={t("app-rail.settings")}
          aria-current={active === "settings" ? "page" : undefined}
          title={t("app-rail.settings")}
          type="button"
          onClick={() => onNavigate("settings")}
        >{active === "settings" && <span className="pointer-events-none absolute left-0 top-1/2 h-9 w-0.5 -translate-y-1/2 rounded-r-full bg-brand" aria-hidden="true" />}<AppNavigationIcon glyph={active === "settings" ? "settingsSelected" : "settings"} /></button>
      </div>
      {serviceIssue && <span className="absolute bottom-3 left-full z-20 ml-2 w-48 rounded-md border border-line bg-surface-2 px-3 py-2 text-xs text-app-text shadow-md" role="alert">{serviceIssue}</span>}
    </nav>
  );
}
