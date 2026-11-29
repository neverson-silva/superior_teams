import {
  Bell, CalendarDays, Folder, Grid2X2, HelpCircle, MessageSquare, MoreHorizontal,
  Phone, Settings, Users,
} from "lucide-react";
import { useLocale } from "../i18n/LocaleProvider";

type Destination = "chat" | "teams" | "calendar" | "settings";

export function AppRail({
  active,
  onNavigate,
}: {
  active: Destination;
  onNavigate: (destination: Destination) => void;
}) {
  const { t } = useLocale();
  const main = [
    { id: "activity", label: t("app-rail.activity"), icon: Bell },
    { id: "chat", label: t("app-rail.chat"), icon: MessageSquare },
    { id: "teams", label: t("app-rail.teams"), icon: Users },
    { id: "calendar", label: t("app-rail.calendar"), icon: CalendarDays },
    { id: "calls", label: t("app-rail.calls"), icon: Phone },
    { id: "files", label: t("app-rail.files"), icon: Folder },
  ] as const;

  return (
    <nav className="flex min-h-0 w-[60px] shrink-0 flex-col items-center justify-between border-r border-line bg-[var(--app-rail-material)] px-1 py-3 pb-2 group-data-[native-window-material=true]/app:bg-[color-mix(in_srgb,var(--app-rail-material)_90%,transparent)] group-data-[native-window-material=true]/app:[-webkit-backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[backdrop-filter:blur(22px)_saturate(125%)] group-data-[native-window-material=true]/app:[border-bottom-left-radius:12px] max-[900px]:w-[56px] max-[900px]:px-1 max-[680px]:fixed max-[680px]:bottom-0 max-[680px]:left-0 max-[680px]:right-0 max-[680px]:z-10 max-[680px]:h-14 max-[680px]:w-full max-[680px]:flex-row max-[680px]:border-r-0 max-[680px]:border-t max-[680px]:border-line max-[680px]:px-1 max-[680px]:py-[3px]" aria-label={t("app-rail.navigation")}>
      <div className="relative isolate flex w-full flex-col items-center gap-1 max-[680px]:grid max-[680px]:w-auto max-[680px]:flex-1 max-[680px]:grid-cols-3 max-[680px]:items-center max-[680px]:gap-0">
        <div className="pointer-events-none absolute left-0 top-0 z-0 h-[46px] w-[52px] rounded-[9px] bg-rail-items-before-background transition-transform duration-[380ms] ease-out motion-reduce:transition-none max-[900px]:w-12 max-[680px]:hidden" style={{ transform: `translateY(${active === "chat" ? 50 : active === "teams" ? 100 : active === "calendar" ? 150 : -100}px)` }} aria-hidden="true" />
        <div className="pointer-events-none absolute -left-[5px] top-[7px] z-0 h-8 w-[3px] rounded-r bg-brand transition-transform duration-[380ms] max-[900px]:-left-1 max-[680px]:hidden" style={{ transform: `translateY(${active === "chat" ? 50 : active === "teams" ? 100 : active === "calendar" ? 150 : -100}px)` }} aria-hidden="true" />
        <div className="pointer-events-none absolute left-0 top-0 z-0 hidden h-12 w-1/3 rounded-[9px] bg-rail-items-before-background transition-transform duration-[380ms] ease-out motion-reduce:transition-none max-[680px]:block" style={{ transform: `translateX(${active === "chat" ? 0 : active === "teams" ? 100 : active === "calendar" ? 200 : -100}%)` }} aria-hidden="true" />
        {main.map(({ id, label, icon: Icon }) => {
          const isActive = id === active;
          const handleClick = () => {
            if (id === "chat" || id === "teams" || id === "calendar") onNavigate(id);
          };
          return (
            <button
              key={id}
              className={`relative z-[1] flex h-[46px] w-[52px] cursor-pointer flex-col items-center justify-center gap-[3px] rounded-[9px] border-0 bg-transparent text-[11px] text-muted transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12 max-[680px]:h-12 max-[680px]:w-full max-[680px]:text-[9px] ${isActive ? "text-brand-bright" : ""} ${id === "activity" || id === "calls" || id === "files" ? "max-[680px]:hidden" : ""}`}
              onClick={handleClick}
              aria-current={isActive ? "page" : undefined}
              aria-label={label}
              title={label}
              type="button"
            >
              <Icon className={`transition-transform duration-300 ${isActive ? "scale-[1.06]" : ""}`} size={17} strokeWidth={1.8} />
              {id === "activity" && <i className="absolute right-3 top-[10px] h-[7px] w-[7px] rounded-full bg-rail-notice-background" />}
              {id === "chat" && <b className="absolute right-[5px] top-1 grid h-4 w-4 place-items-center rounded-full bg-brand text-[9px] text-text-on-accent">3</b>}
            </button>
          );
        })}
        <button className="relative z-[1] flex h-[42px] w-[52px] cursor-pointer flex-col items-center justify-center gap-[5px] rounded-[9px] border-0 bg-transparent text-[11px] text-muted transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12 max-[680px]:hidden" aria-label={t("app-rail.moreApps")} title={t("app-rail.moreApps")}><MoreHorizontal size={16} /></button>
      </div>
      <div className="flex w-full flex-col items-center gap-1 max-[680px]:hidden">
        <button className="relative z-[1] flex h-[42px] w-[52px] cursor-pointer flex-col items-center justify-center gap-[5px] rounded-[9px] border-0 bg-transparent text-[11px] text-muted transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12" aria-label={t("app-rail.apps")} title={t("app-rail.apps")}><Grid2X2 size={16} /></button>
        <button className="relative z-[1] flex h-[42px] w-[52px] cursor-pointer flex-col items-center justify-center gap-[5px] rounded-[9px] border-0 bg-transparent text-[11px] text-muted transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12" aria-label={t("app-rail.help")} title={t("app-rail.help")}><HelpCircle size={16} /></button>
        <button
          className={`relative z-[1] flex h-[42px] w-[52px] cursor-pointer flex-col items-center justify-center gap-[5px] rounded-[9px] border-0 bg-transparent text-[11px] text-muted transition-colors duration-200 hover:bg-rail-link-hover-background hover:text-app-text max-[900px]:w-12 ${active === "settings" ? "text-brand-bright" : ""}`}
          aria-label={t("app-rail.settings")}
          aria-current={active === "settings" ? "page" : undefined}
          title={t("app-rail.settings")}
          type="button"
          onClick={() => onNavigate("settings")}
        ><Settings size={16} /></button>
      </div>
    </nav>
  );
}
