import { invoke } from "@tauri-apps/api/core";

export type InstantMeeting = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  joinUrl: string;
  attendeeCount: number;
  attendeeListLoaded: boolean;
};

export function createInstantMeeting(title: string, chatId: string) {
  return invoke<InstantMeeting>("create_instant_meeting", { title, chatId });
}

export function openTeamsMeeting(joinUrl: string) {
  return invoke<void>("open_calendar_meeting", { joinUrl });
}
