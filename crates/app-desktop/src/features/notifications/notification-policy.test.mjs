import test from "node:test";
import assert from "node:assert/strict";
import { classifyNotificationCategory, decideChatNotification, notificationChatIdFromAction } from "./notification-policy.ts";

const base = {
  accountAllowsBanner: true,
  accountAllowsPersonalMention: true,
  accountAllowsEveryoneMention: true,
  conversationMuted: false,
  desktopOverride: "inherit",
  category: "message",
  showPreview: true,
  ownMessage: false,
  activeConversation: false,
  appFocused: false,
  doNotDisturb: false,
  osPermission: true,
};

test("delivers an allowed chat message with preview", () => {
  assert.deepEqual(decideChatNotification(base), { deliver: true, includePreview: true, reason: "delivered" });
});

test("respects account, conversation, presence, foreground and OS suppression", () => {
  for (const [field, value, reason] of [
    ["accountAllowsBanner", false, "message-banner-off"],
    ["conversationMuted", true, "conversation-muted"],
    ["doNotDisturb", true, "do-not-disturb"],
    ["osPermission", false, "os-permission"],
    ["ownMessage", true, "own-message"],
  ]) {
    assert.equal(decideChatNotification({ ...base, [field]: value }).reason, reason);
  }
  assert.equal(decideChatNotification({ ...base, activeConversation: true, appFocused: true }).reason, "conversation-in-foreground");
});

test("hides message text when account preview is disabled", () => {
  const decision = decideChatNotification({ ...base, showPreview: false });
  assert.equal(decision.deliver, true);
  assert.equal(decision.includePreview, false);
});

test("applies the category-specific global switches and per-chat desktop override", () => {
  assert.equal(decideChatNotification({ ...base, category: "personal-mention", accountAllowsPersonalMention: false }).reason, "personal-mention-banner-off");
  assert.equal(decideChatNotification({ ...base, category: "everyone-mention", accountAllowsEveryoneMention: false }).reason, "everyone-mention-banner-off");
  assert.equal(decideChatNotification({ ...base, desktopOverride: "off" }).reason, "conversation-desktop-off");
  assert.equal(decideChatNotification({ ...base, desktopOverride: "on", accountAllowsBanner: false }).deliver, false);
  assert.equal(decideChatNotification({ ...base, conversationMuted: true, category: "personal-mention" }).reason, "conversation-muted");
});

test("classifies only a self-targeted or everyone mention from preserved message metadata", () => {
  assert.equal(classifyNotificationCategory([{ mentioned: { user: { id: "8:orgid:1111-2222" } }, mentionText: "N" }], "11112222"), "personal-mention");
  assert.equal(classifyNotificationCategory([{ mentionText: "@everyone" }], "11112222"), "everyone-mention");
  assert.equal(classifyNotificationCategory([{ mentionText: "Rafael", mentioned: { user: { id: "other-user" } } }], "11112222"), "message");
  assert.equal(classifyNotificationCategory([], "11112222"), "message");
});

test("extracts only a bounded chat id from notification click metadata", () => {
  assert.equal(notificationChatIdFromAction({ extra: { chatId: "chat-1", messageId: "m-1" } }), "chat-1");
  assert.equal(notificationChatIdFromAction({ extra: { chatId: "  " } }), null);
  assert.equal(notificationChatIdFromAction({ extra: { chatId: "x".repeat(513) } }), null);
  assert.equal(notificationChatIdFromAction(null), null);
});
