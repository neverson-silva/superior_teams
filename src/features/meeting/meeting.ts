import { invoke } from "@tauri-apps/api/core";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";

export type InstantMeeting = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  joinUrl: string;
  attendeeCount: number;
  attendeeListLoaded: boolean;
};

export function createInstantMeeting(title: string, chatId?: string) {
  return invoke<InstantMeeting>("create_instant_meeting", { title, chatId: chatId ?? null });
}

export function openTeamsMeeting(joinUrl: string) {
  return invoke<void>("open_calendar_meeting", { joinUrl });
}

export async function openMeetingPrejoinWindow(title: string, joinUrl: string) {
  const url = new URL("meeting.html", window.location.href);
  url.searchParams.set("title", title);
  url.searchParams.set("joinUrl", joinUrl);

  const label = `meeting-${Date.now()}`;
  const meetingWindow = new WebviewWindow(label, {
    url: url.toString(),
    title: `Pré-ingresso · ${title}`,
    width: 1120,
    height: 760,
    minWidth: 820,
    minHeight: 620,
    center: true,
    focus: true,
    decorations: true,
    resizable: true,
    shadow: true,
  });

  await new Promise<void>((resolve, reject) => {
    void meetingWindow.once("tauri://created", () => resolve());
    void meetingWindow.once<string>("tauri://error", (event) => reject(new Error(event.payload)));
  });
}
