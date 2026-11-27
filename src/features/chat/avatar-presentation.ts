export type AvatarPresentation = "meeting" | "chat-photo" | "group-grid" | "person-photo" | "fallback";

export function needsDisplayUserId(group: boolean, chatId: string, profileUserId: string) {
  return !profileUserId && (group || chatId === "48:notes");
}

export function avatarPresentation({
  group,
  meeting = false,
  hasMembers,
  hasCustomAvatar,
  hasCustomPhoto,
}: {
  group: boolean;
  meeting?: boolean;
  hasMembers: boolean;
  hasCustomAvatar: boolean;
  hasCustomPhoto: boolean;
}): AvatarPresentation {
  // Teams gives meeting conversations a stable calendar identity. Participant
  // photos belong to the roster, not to the meeting chat avatar.
  if (meeting) return "meeting";
  // A configured chat image belongs to the conversation itself. While its
  // authenticated image fetch is pending, keep the chat identity placeholder;
  // never replace that configured image with the participants' photo grid.
  if (group && hasCustomAvatar) return hasCustomPhoto ? "chat-photo" : "fallback";
  if (hasCustomPhoto) return "chat-photo";
  if (group && hasMembers) return "group-grid";
  if (hasMembers) return "person-photo";
  return "fallback";
}
