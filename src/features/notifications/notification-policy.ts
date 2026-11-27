export type NotificationCategory = "message" | "personal-mention" | "everyone-mention";
export type DesktopNotificationOverride = "inherit" | "on" | "off";

export type NotificationPolicyInput = {
  category: NotificationCategory;
  accountAllowsBanner: boolean;
  accountAllowsPersonalMention: boolean;
  accountAllowsEveryoneMention: boolean;
  conversationMuted: boolean;
  desktopOverride: DesktopNotificationOverride;
  showPreview: boolean;
  ownMessage: boolean;
  activeConversation: boolean;
  appFocused: boolean;
  doNotDisturb: boolean;
  osPermission: boolean;
};

export type NotificationDecision = { deliver: boolean; includePreview: boolean; reason: string };

function normalizedUserId(value: string): string {
  return value.trim().toLowerCase().replace(/^8:orgid:/, "").replace(/[^a-z0-9]/g, "");
}

export function classifyNotificationCategory(mentions: unknown, currentUserId: string): NotificationCategory {
  const entries = Array.isArray(mentions) ? mentions : [];
  let personal = false;
  let everyone = false;
  const visit = (value: unknown, inMentionedIdentity = false): void => {
    if (!value || typeof value !== "object") return;
    if (Array.isArray(value)) {
      for (const child of value) visit(child, inMentionedIdentity);
      return;
    }
    const record = value as Record<string, unknown>;
    const text = [record.mentionText, record.displayName, record.name]
      .find((item): item is string => typeof item === "string")?.trim().toLowerCase();
    if (text === "@everyone" || text === "everyone" || text === "@all") everyone = true;
    for (const [key, child] of Object.entries(record)) {
      const isIdentity = inMentionedIdentity || key.toLowerCase() === "mentioned" || key.toLowerCase() === "user";
      if (isIdentity && typeof child === "string" && ["id", "userid", "objectid", "mri"].includes(key.toLowerCase())) {
        const target = normalizedUserId(child);
        if (target && target === normalizedUserId(currentUserId)) personal = true;
      } else if (typeof child === "object") visit(child, isIdentity);
    }
  };
  visit(entries);
  if (personal) return "personal-mention";
  if (everyone) return "everyone-mention";
  return "message";
}

export function notificationChatIdFromAction(value: unknown): string | null {
  if (!value || typeof value !== "object") return null;
  const extra = (value as { extra?: unknown }).extra;
  if (!extra || typeof extra !== "object") return null;
  const chatId = (extra as { chatId?: unknown }).chatId;
  return typeof chatId === "string" && chatId.trim().length > 0 && chatId.length <= 512
    ? chatId
    : null;
}

export function decideChatNotification(input: NotificationPolicyInput): NotificationDecision {
  if (input.ownMessage) return { deliver: false, includePreview: false, reason: "own-message" };
  if (!input.osPermission) return { deliver: false, includePreview: false, reason: "os-permission" };
  if (input.conversationMuted) return { deliver: false, includePreview: false, reason: "conversation-muted" };
  if (input.desktopOverride === "off") return { deliver: false, includePreview: false, reason: "conversation-desktop-off" };
  const categoryEnabled = input.category === "personal-mention"
    ? input.accountAllowsPersonalMention
    : input.category === "everyone-mention"
      ? input.accountAllowsEveryoneMention
      : input.accountAllowsBanner;
  if (!categoryEnabled) return { deliver: false, includePreview: false, reason: `${input.category}-banner-off` };
  if (input.doNotDisturb) return { deliver: false, includePreview: false, reason: "do-not-disturb" };
  if (input.activeConversation && input.appFocused) return { deliver: false, includePreview: false, reason: "conversation-in-foreground" };
  return { deliver: true, includePreview: input.showPreview, reason: "delivered" };
}
