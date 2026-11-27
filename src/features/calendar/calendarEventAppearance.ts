import type { CalendarEvent } from "./calendar";

export function calendarEventAppearance(event: CalendarEvent) {
  switch (event.showAs) {
    case "busy":
      return { fill: "bg-calendar-event-busy-fill", text: "text-app-text", pill: "bg-calendar-event-busy", label: "Ocupado" };
    case "tentative":
      return { fill: "bg-calendar-event-tentative-fill", text: "text-app-text", pill: "bg-calendar-event-tentative-pattern", label: "Provisório" };
    case "outOfOffice":
      return { fill: "bg-calendar-event-out-of-office-fill", text: "text-app-text", pill: "bg-calendar-event-oof-pattern", label: "Fora do escritório" };
    case "free":
      return { fill: "bg-calendar-event-free-fill", text: "text-app-text", pill: "", label: "Livre" };
    case "workingElsewhere":
      return { fill: "bg-calendar-event-working-elsewhere-fill", text: "text-app-text", pill: "bg-calendar-event-busy", label: "Trabalhando em outro local" };
    default:
      return { fill: "bg-calendar-event-unknown-fill", text: "text-muted", pill: "bg-calendar-event-unknown", label: "Disponibilidade desconhecida" };
  }
}
