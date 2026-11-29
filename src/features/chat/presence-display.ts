import type { AvatarPresence } from "../../components/Avatar";
import type { AppLocale } from "../../i18n/locale";

export type { AvatarPresence } from "../../components/Avatar";

const labels: Record<AppLocale, Record<AvatarPresence, string>> = {
  "pt-BR": {
  online: "Disponível",
  busy: "Ocupado",
  "in-call": "Em chamada",
  "in-meeting": "Em reunião",
  dnd: "Não incomodar",
  presenting: "Apresentando",
  focusing: "Em foco",
  away: "Ausente",
  "be-right-back": "Volto logo",
  "available-idle": "Ausente · inativo",
  inactive: "Ausente · inativo",
  offline: "Offline",
  "appear-offline": "Aparecer offline",
  "out-of-office": "Fora do escritório",
  "out-of-office-available": "Fora do escritório · disponível",
  "out-of-office-in-call": "Fora do escritório · em chamada",
  unknown: "Presença desconhecida",
  },
  es: {
    online: "Disponible", busy: "Ocupado", "in-call": "En una llamada", "in-meeting": "En una reunión", dnd: "No molestar", presenting: "Presentando", focusing: "Enfocado", away: "Ausente", "be-right-back": "Vuelvo enseguida", "available-idle": "Ausente · inactivo", inactive: "Ausente · inactivo", offline: "Desconectado", "appear-offline": "Aparecer desconectado", "out-of-office": "Fuera de la oficina", "out-of-office-available": "Fuera de la oficina · disponible", "out-of-office-in-call": "Fuera de la oficina · en una llamada", unknown: "Presencia desconocida",
  },
  "en-US": {
    online: "Available", busy: "Busy", "in-call": "In a call", "in-meeting": "In a meeting", dnd: "Do not disturb", presenting: "Presenting", focusing: "Focusing", away: "Away", "be-right-back": "Be right back", "available-idle": "Away · inactive", inactive: "Away · inactive", offline: "Offline", "appear-offline": "Appear offline", "out-of-office": "Out of office", "out-of-office-available": "Out of office · available", "out-of-office-in-call": "Out of office · in a call", unknown: "Presence unknown",
  },
  fr: {
    online: "Disponible", busy: "Occupé", "in-call": "En appel", "in-meeting": "En réunion", dnd: "Ne pas déranger", presenting: "Présentation", focusing: "Concentration", away: "Absent", "be-right-back": "De retour bientôt", "available-idle": "Absent · inactif", inactive: "Absent · inactif", offline: "Hors ligne", "appear-offline": "Apparaître hors ligne", "out-of-office": "Absent du bureau", "out-of-office-available": "Absent du bureau · disponible", "out-of-office-in-call": "Absent du bureau · en appel", unknown: "Présence inconnue",
  },
};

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
  return labels[locale][toAvatarPresence(availability, activity, outOfOffice)];
}

export function presenceLabel(presence: AvatarPresence, locale: AppLocale = "pt-BR") {
  return labels[locale][presence];
}
