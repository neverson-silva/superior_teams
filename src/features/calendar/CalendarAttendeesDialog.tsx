import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState } from "react";
import { ArrowClockwiseRegular, PeopleRegular } from "@fluentui/react-icons";
import { useVirtualizer } from "@tanstack/react-virtual";
import { CalendarDialog } from "./CalendarDialog";
import { calendarIssue, loadCalendarEventAttendees, type CalendarEventAttendees } from "./calendar";

export function CalendarAttendeesDialog({ eventId, onClose }: { eventId: string; onClose: () => void }) {
  const { t } = useLocale();
  const [result, setResult] = useState<CalendarEventAttendees | null>(null);
  const [issue, setIssue] = useState("");
  const [loading, setLoading] = useState(true);
  const attendees = result?.attendees ?? [];
  const listRef = useRef<HTMLUListElement>(null);
  const virtualizer = useVirtualizer({
    count: attendees.length,
    getScrollElement: () => listRef.current,
    estimateSize: () => 54,
    overscan: 4,
  });

  useEffect(() => {
    let active = true;
    void loadCalendarEventAttendees(eventId).then(
      (attendees) => { if (active) setResult(attendees); },
      (error: unknown) => { if (active) setIssue(calendarIssue(error, t("calendar-dialog.attendeeLoadError"))); },
    ).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [eventId]);

  return (
    <CalendarDialog title={t("calendar-dialog.attendees")} busy={loading} onClose={onClose}>
      <div className="grid gap-3 p-4">
        {loading && <p className="flex items-center gap-2 text-sm text-muted" role="status"><ArrowClockwiseRegular fontSize={15} className="animate-spin" /> {t("calendar-dialog.loadingAttendees")}</p>}
        {issue && <p className="text-sm text-danger" role="alert">{issue}</p>}
        {!loading && !issue && result?.hiddenByEvent && <p className="text-sm text-muted">{t("calendar-dialog.restricted")}</p>}
        {!loading && !issue && result && !result.hiddenByEvent && result.attendees.length === 0 && <p className="text-sm text-muted">{t("calendar-dialog.noAttendees")}</p>}
        {result && !result.hiddenByEvent && attendees.length > 0 && (
          <ul ref={listRef} className="relative max-h-[min(58vh,_520px)] overflow-auto" aria-label={t("calendar-dialog.eventAttendees")} style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((virtualItem) => {
              const attendee = attendees[virtualItem.index];
              const index = virtualItem.index;
              const title = attendee.name?.trim() || attendee.email?.trim() || t("calendar-dialog.attendee");
              const response = attendee.response?.trim().toLocaleLowerCase();
              const type = attendee.attendeeType?.trim().toLocaleLowerCase();
              const typeLabel = type === "required" ? t("calendar-dialog.required") : type === "optional" ? t("calendar-dialog.optional") : type === "resource" ? t("calendar-dialog.resource") : undefined;
              const responseLabel = response === "accepted" ? t("calendar-dialog.accepted")
                : response === "declined" ? t("calendar-dialog.declined")
                  : response === "tentative" || response === "tentativelyaccepted" ? t("calendar-dialog.tentative")
                    : response === "noresponse" || response === "notresponded" || response === "none" ? t("calendar-dialog.noResponse")
                      : undefined;
              return (
                <li key={`${attendee.email ?? title}:${index}`} ref={virtualizer.measureElement} data-index={virtualItem.index} className="absolute left-0 top-0 flex min-h-12 w-full items-center gap-3 rounded-md px-2 py-1.5 hover:bg-surface-2" style={{ transform: `translateY(${virtualItem.start}px)` }}>
                  <span className="grid size-8 shrink-0 place-items-center rounded-full bg-surface-2 text-muted"><PeopleRegular fontSize={15} /></span>
                  <span className="grid min-w-0 flex-1 gap-0.5">
                    <span className="truncate text-sm text-app-text">{title}</span>
                    {attendee.email && attendee.name && <span className="truncate text-xs text-muted">{attendee.email}</span>}
                  </span>
                  <span className="shrink-0 text-right text-[11px] text-muted">
                    {typeLabel && <span className="block">{typeLabel}</span>}
                    {responseLabel && <span className="block">{responseLabel}</span>}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
        {result?.truncated && <p className="text-xs text-muted">{t("calendar-dialog.truncatedAttendees")}</p>}
      </div>
    </CalendarDialog>
  );
}
