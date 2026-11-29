import type { AvatarPresence } from "../../components/Avatar";
import { formatMessage } from "../../i18n/format";
import type { AppLocale } from "../../i18n/locale";

export type { AvatarPresence } from "../../components/Avatar";

const inCallValues = new Set(["inacall", "inconferencecall"]);
const inMeetingValues = new Set(["inameeting"]);
const awayValues = new Set(["away"]);
const beRightBackValues = new Set(["berightback"]);
const availableIdleValues = new Set(["availableidle", "inactive"]);
const unknownValues = new Set(["unknown", "presenceunknown"]);

export function toAvatarPresence(
  availability?: string | null,
  activity?: string | null,
  outOfOffice = false,
): AvatarPresence {
  const state = availability?.trim().toLocaleLowerCase() ?? "";
  const activityState = activity?.trim().toLocaleLowerCase() ?? "";
  const isOutOfOffice = outOfOffice || state === "outofoffice" || activityState === "outofoffice";

  if (isOutOfOffice) {
    if (inCallValues.has(activityState)) return "out-of-office-in-call";
    if (state === "available" || activityState === "available") return "out-of-office-available";
    return "out-of-office";
  }
  if (inCallValues.has(activityState) || inCallValues.has(state)) return "in-call";
  if (inMeetingValues.has(activityState) || inMeetingValues.has(state)) return "in-meeting";
  if (activityState === "presenting" || state === "presenting") return "presenting";
  if (activityState === "focusing" || state === "focusing") return "focusing";
  if (beRightBackValues.has(activityState) || beRightBackValues.has(state)) return "be-right-back";
  if (awayValues.has(activityState) || awayValues.has(state)) return "away";
  if (availableIdleValues.has(activityState) || availableIdleValues.has(state)) return activityState === "inactive" || state === "inactive" ? "inactive" : "available-idle";
  if (state === "busy" || state === "busyidle" || activityState === "busy" || activityState === "busyidle") return "busy";
  if (state === "donotdisturb" || state === "urgentinterruptionsonly" || activityState === "donotdisturb") return "dnd";
  if (state === "offline" || activityState === "offline") {
    return activityState === "offwork" ? "appear-offline" : "offline";
  }
  if (activityState === "offwork" || state === "offwork") return "appear-offline";
  if (state === "available" || activityState === "available") return "online";
  if (unknownValues.has(state) || unknownValues.has(activityState)) return "unknown";
  return "unknown";
}

export function conversationAvatarPresence(
  isGroup: boolean,
  availability?: string | null,
  activity?: string | null,
  outOfOffice = false,
): AvatarPresence | undefined {
  if (isGroup) return undefined;
  return toAvatarPresence(availability, activity, outOfOffice);
}

export function conversationPresenceUserId(
  isGroup: boolean,
  chatId: string,
  participantUserIds: string[],
  currentUserId?: string | null,
) {
  if (isGroup) return undefined;
  if (chatId === "48:notes") return currentUserId?.trim() || undefined;
  const participantId = participantUserIds.find((userId) => userId.trim());
  return participantId || undefined;
}

export function describePresence(
  availability?: string | null,
  activity?: string | null,
  outOfOffice = false,
  locale: AppLocale = "pt-BR",
) {
  return presenceLabel(toAvatarPresence(availability, activity, outOfOffice), locale);
}

export function presenceLabel(presence: AvatarPresence, locale: AppLocale = "pt-BR") {
  return formatMessage(locale, `presence.status.${presence}`);
}
