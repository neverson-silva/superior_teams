import type { CalendarEvent } from "./calendar";
import type { AppLocale } from "../../i18n/locale";

const labels: Record<AppLocale, { busy: string; tentative: string; outOfOffice: string; free: string; workingElsewhere: string; unknown: string }> = {
  "pt-BR": { busy: "Ocupado", tentative: "Provisório", outOfOffice: "Fora do escritório", free: "Livre", workingElsewhere: "Trabalhando em outro local", unknown: "Disponibilidade desconhecida" },
  es: { busy: "Ocupado", tentative: "Provisional", outOfOffice: "Fuera de la oficina", free: "Libre", workingElsewhere: "Trabajando desde otro lugar", unknown: "Disponibilidad desconocida" },
  "en-US": { busy: "Busy", tentative: "Tentative", outOfOffice: "Out of office", free: "Free", workingElsewhere: "Working elsewhere", unknown: "Availability unknown" },
  fr: { busy: "Occupé", tentative: "Provisoire", outOfOffice: "Absent du bureau", free: "Libre", workingElsewhere: "Travaille depuis un autre lieu", unknown: "Disponibilité inconnue" },
};

export function calendarEventAppearance(event: CalendarEvent, locale: AppLocale) {
  const t = labels[locale];
  switch (event.showAs) {
    case "busy":
      return { fill: "bg-calendar-event-busy-fill", text: "text-app-text", pill: "bg-calendar-event-busy", label: t.busy };
    case "tentative":
      return { fill: "bg-calendar-event-tentative-fill", text: "text-app-text", pill: "bg-calendar-event-tentative-pattern", label: t.tentative };
    case "outOfOffice":
      return { fill: "bg-calendar-event-out-of-office-fill", text: "text-app-text", pill: "bg-calendar-event-oof-pattern", label: t.outOfOffice };
    case "free":
      return { fill: "bg-calendar-event-free-fill", text: "text-app-text", pill: "", label: t.free };
    case "workingElsewhere":
      return { fill: "bg-calendar-event-working-elsewhere-fill", text: "text-app-text", pill: "bg-calendar-event-busy", label: t.workingElsewhere };
    default:
      return { fill: "bg-calendar-event-unknown-fill", text: "text-muted", pill: "bg-calendar-event-unknown", label: t.unknown };
  }
}
