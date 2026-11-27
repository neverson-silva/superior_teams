import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";

import { avatarPresentation, needsDisplayUserId } from "./avatar-presentation.ts";
import { customAvatarRetryDelay } from "./chat-avatar-retry.ts";
import { mergeConversationMetadata } from "./chat-types.ts";
import { chatSectionsAvailability, hydrateSectionSnapshot, includeFavoritesSelfChat, sectionChatLoadPolicy } from "./chat-sections-model.ts";
import { conversationAvatarPresence, conversationPresenceUserId, describePresence, toAvatarPresence } from "./presence-display.ts";
import { canUseCachedAccountIdentity, resolveCurrentTeamsUserId, shouldRetainAccountCacheDuringSignIn, shouldShowAccountPresenceIndicator } from "../../lib/account-identity.ts";
import { isCacheableCurrentUserPhoto } from "../../lib/profile-photos.ts";

test("groups without a custom photo use the participant grid", () => {
  assert.equal(avatarPresentation({ group: true, hasMembers: true, hasCustomAvatar: false, hasCustomPhoto: false }), "group-grid");
});

test("configured group photos are never replaced by the participant grid", () => {
  assert.equal(avatarPresentation({ group: true, hasMembers: true, hasCustomAvatar: true, hasCustomPhoto: false }), "fallback");
  assert.equal(avatarPresentation({ group: true, hasMembers: true, hasCustomAvatar: true, hasCustomPhoto: true }), "chat-photo");
});

test("custom photo failures retry with a bounded backoff", () => {
  assert.deepEqual([0, 1, 2, 3].map(customAvatarRetryDelay), [1_500, 5_000, 15_000, null]);
});

test("one-to-one avatars retain a neutral status dot until presence arrives; groups have none", () => {
  assert.equal(conversationAvatarPresence(false), "unknown");
  assert.equal(conversationAvatarPresence(false, "Available"), "online");
  assert.equal(conversationAvatarPresence(true, "Available"), undefined);
});

test("the saved self conversation uses the signed-in user's presence record", () => {
  assert.equal(conversationPresenceUserId(false, "48:notes", [], "current-user"), "current-user");
  assert.equal(conversationPresenceUserId(false, "chat-id", ["peer-user"], "current-user"), "peer-user");
  assert.equal(conversationPresenceUserId(true, "group-id", ["member"], "current-user"), undefined);
});

test("away activity stays yellow even when Teams reports Available or PresenceUnknown availability", () => {
  assert.equal(toAvatarPresence("Available", "Away"), "away");
  assert.equal(toAvatarPresence("PresenceUnknown", "Away"), "away");
  assert.equal(toAvatarPresence("Unknown", "AvailableIdle"), "available-idle");
  assert.equal(conversationAvatarPresence(false, "PresenceUnknown", "Away"), "away");
  assert.equal(describePresence("Available", "Away"), "Ausente");
});

test("presence mapping retains activity-specific states and out-of-office combinations", () => {
  assert.equal(toAvatarPresence("Available", "Available"), "online");
  assert.equal(toAvatarPresence("Busy", "InACall"), "in-call");
  assert.equal(describePresence("Busy", "InACall"), "Em chamada");
  assert.equal(toAvatarPresence("Busy", "InAMeeting"), "in-meeting");
  assert.equal(describePresence("Busy", "InAMeeting"), "Em reunião");
  assert.equal(toAvatarPresence("DoNotDisturb", "Presenting"), "presenting");
  assert.equal(describePresence("DoNotDisturb", "Presenting"), "Apresentando");
  assert.equal(toAvatarPresence("DoNotDisturb", "Focusing"), "focusing");
  assert.equal(describePresence("DoNotDisturb", "Focusing"), "Em foco");
  assert.equal(toAvatarPresence("BeRightBack", "BeRightBack"), "be-right-back");
  assert.equal(describePresence("BeRightBack", "BeRightBack"), "Volto logo");
  assert.equal(toAvatarPresence("Offline", "OffWork"), "appear-offline");
  assert.equal(describePresence("Offline", "OffWork"), "Aparecer offline");
  assert.equal(toAvatarPresence("Available", "Available", true), "out-of-office-available");
  assert.equal(toAvatarPresence("Busy", "InACall", true), "out-of-office-in-call");
  assert.equal(describePresence("Busy", "InACall", true), "Fora do escritório · em chamada");
  assert.equal(toAvatarPresence(null, null), "unknown");
  assert.equal(describePresence(null, null), "Presença desconhecida");
});

test("the durable Teams user ID keeps own-avatar and status features alive if Graph profile is unavailable", () => {
  assert.equal(resolveCurrentTeamsUserId("", "  42fa02ac-c7ec-46d5-8235-38d29becda00 "), "42fa02ac-c7ec-46d5-8235-38d29becda00");
  assert.equal(resolveCurrentTeamsUserId("graph-id", "cached-id"), "graph-id");
});

test("cached account identity stays available during reauthentication when its account scope is safe", () => {
  assert.equal(canUseCachedAccountIdentity("needs-attention", true), true);
  assert.equal(canUseCachedAccountIdentity("authenticated", true), true);
  assert.equal(canUseCachedAccountIdentity("anonymous", true), false);
  assert.equal(canUseCachedAccountIdentity("needs-attention", false), false);
});

test("starting embedded sign-in preserves an already safe local account cache", () => {
  assert.equal(shouldRetainAccountCacheDuringSignIn("needs-attention", true), true);
  assert.equal(shouldRetainAccountCacheDuringSignIn("authenticated", true), true);
  assert.equal(shouldRetainAccountCacheDuringSignIn("anonymous", false), false);
  assert.equal(shouldRetainAccountCacheDuringSignIn("needs-attention", false), false);
});

test("the own presence dot stays attached to cached identity while reauthenticating", () => {
  assert.equal(shouldShowAccountPresenceIndicator("teams-user", "needs-attention", true), true);
  assert.equal(shouldShowAccountPresenceIndicator("", "authenticated", true), false);
  assert.equal(shouldShowAccountPresenceIndicator("teams-user", "anonymous", false), false);
});

test("direct chats keep the participant photo and empty groups keep the identity fallback", () => {
  assert.equal(avatarPresentation({ group: false, hasMembers: true, hasCustomAvatar: false, hasCustomPhoto: false }), "person-photo");
  assert.equal(avatarPresentation({ group: true, hasMembers: false, hasCustomAvatar: false, hasCustomPhoto: false }), "fallback");
});

test("the Favorites self chat resolves the same durable user ID used by group avatars", () => {
  assert.equal(needsDisplayUserId(false, "48:notes", ""), true);
  assert.equal(needsDisplayUserId(false, "48:notes", "profile-id"), false);
  assert.equal(needsDisplayUserId(false, "chat-id", ""), false);
  assert.equal(needsDisplayUserId(true, "group-id", ""), true);
});

test("self-chat avatar reads presence through the same current Teams identity resolver as the profile", () => {
  const avatar = readFileSync(new URL("./ConversationAvatar.tsx", import.meta.url), "utf8");
  assert.match(avatar, /useCurrentTeamsUserId\(\)/);
  assert.doesNotMatch(avatar, /loadDisplayUserId|profileUserId\s*\|\|\s*displayUserId/);
});

test("group avatar grids stay clean while offline X and away clock share one outer badge size", () => {
  const conversationAvatar = readFileSync(new URL("./ConversationAvatar.tsx", import.meta.url), "utf8");
  const groupAvatar = conversationAvatar.match(/function GroupMemberAvatar\([\s\S]*?\n\}/)?.[0] ?? "";
  assert.ok(groupAvatar);
  assert.doesNotMatch(groupAvatar, /PresenceIndicator|presenceKey/);

  const avatar = readFileSync(new URL("../../components/Avatar.tsx", import.meta.url), "utf8");
  assert.match(avatar, /sm:\s*"size-3\.5"[\s\S]*?md:\s*"size-4"[\s\S]*?lg:\s*"size-5"[\s\S]*?xl:\s*"size-6"/);
  assert.match(avatar, /sm:\s*"size-2\.5"[\s\S]*?md:\s*"size-3"[\s\S]*?lg:\s*"size-3\.5"[\s\S]*?xl:\s*"size-4\.5"/);
  assert.match(avatar, /sm:\s*"absolute -bottom-2 -right-2"/);
  assert.match(avatar, /const symbolColor = isOffline \? "text-text-on-accent"/);
  assert.match(avatar, /strokeWidth=\{2\.2\}/);
});

test("dark outgoing chat bubbles retain the requested Teams-like background", () => {
  const styles = readFileSync(new URL("../../styles.css", import.meta.url), "utf8");
  const darkTheme = styles.match(/:root,\s*:root\[data-theme="dark"\]\s*\{([\s\S]*?)\n\}/)?.[1] ?? "";
  assert.match(darkTheme, /--message-outgoing:\s*#2B2B40\s*;/);
  const chatScreen = readFileSync(new URL("./ChatScreen.tsx", import.meta.url), "utf8");
  assert.match(chatScreen, /message\.isMine\s*\?\s*"rounded-tr-sm bg-message-outgoing text-message-outgoing-text"/);
});

test("a missing current-user photo does not suppress the normal user-photo fallback", () => {
  assert.equal(isCacheableCurrentUserPhoto(null), false);
  assert.equal(isCacheableCurrentUserPhoto("data:image/png;base64,AA=="), true);
  const photoLoader = readFileSync(new URL("../../lib/profile-photos.ts", import.meta.url), "utf8");
  const cachedRead = photoLoader.indexOf('"get_cached_chat_avatar_photos"');
  const remoteRead = photoLoader.indexOf('"current_user_photo"');
  assert.ok(cachedRead >= 0 && cachedRead < remoteRead, "the signed-in avatar should paint from SQLite before Graph refresh");
});

test("an empty catalog refresh cannot erase cached avatar members or custom photo metadata", () => {
  const previous = {
    id: "chat-1",
    title: "Grupo",
    preview: "Olá",
    lastMessageAt: null,
    chatType: "group",
    isUnread: false,
    avatarMembers: [{ userId: "person-1", displayName: "Pessoa" }],
    hasCustomAvatar: true,
    avatarPhotoRef: "URL@https://example.invalid/avatar",
  };
  const incoming = {
    ...previous,
    preview: "Atualizado",
    avatarMembers: [],
    hasCustomAvatar: false,
    avatarPhotoRef: null,
  };
  const merged = mergeConversationMetadata(previous, incoming);
  assert.equal(merged.preview, "Atualizado");
  assert.deepEqual(merged.avatarMembers, previous.avatarMembers);
  assert.equal(merged.hasCustomAvatar, true);
  assert.equal(merged.avatarPhotoRef, previous.avatarPhotoRef);
});

test("cached sections hydrate an offline start but never overwrite a newer remote result", () => {
  const cached = [{ id: "favorites", title: "Favoritos", kind: "favorites", expanded: true, chatIds: ["chat-1"] }];
  assert.deepEqual(hydrateSectionSnapshot(null, cached), cached);
  const remote = [];
  assert.equal(hydrateSectionSnapshot(remote, cached), remote);
});

test("Favorites materializes the Teams self chat even though it is absent from the regular catalog", () => {
  const favorites = [{ id: "favorites", title: "Favoritos", kind: "favorites", expanded: true, chatIds: ["48:notes", "chat-1"] }];
  const chats = [{ id: "chat-1", title: "Grupo", preview: "Oi", lastMessageAt: null, chatType: "group", isUnread: false, avatarMembers: [] }];
  const items = includeFavoritesSelfChat(chats, favorites, "Neverson Bento da Silva");
  assert.deepEqual(items.map((chat) => chat.id), ["chat-1", "48:notes"]);
  assert.equal(items[1].title, "Neverson Bento da Silva");
  assert.equal(items[1].preview, "");
  assert.equal(items[1].chatType, "oneOnOne");
  assert.deepEqual(includeFavoritesSelfChat(items, favorites, "Neverson"), items);
  assert.equal(includeFavoritesSelfChat(chats, [], "Neverson"), chats);
});

test("section reads start when the account-scoped cache is ready, without waiting for a window frame", () => {
  assert.deepEqual(chatSectionsAvailability("authenticated", true, true), { cacheEnabled: true, remoteEnabled: true });
  assert.deepEqual(chatSectionsAvailability("needs-attention", true, true), { cacheEnabled: true, remoteEnabled: true });
  assert.deepEqual(chatSectionsAvailability("anonymous", true, true), { cacheEnabled: true, remoteEnabled: false });
  assert.deepEqual(chatSectionsAvailability("authenticated", true, false), { cacheEnabled: false, remoteEnabled: false });
  assert.deepEqual(chatSectionsAvailability("authenticated", false, true), { cacheEnabled: false, remoteEnabled: false });
});

test("section conversations hydrate from SQLite during reauthentication without remote requests", () => {
  assert.deepEqual(sectionChatLoadPolicy("needs-attention", true), { enabled: true, allowRemote: false });
  assert.deepEqual(sectionChatLoadPolicy("authenticated", true), { enabled: true, allowRemote: true });
  assert.deepEqual(sectionChatLoadPolicy("anonymous", false), { enabled: false, allowRemote: false });
  assert.deepEqual(sectionChatLoadPolicy("checking", false), { enabled: false, allowRemote: false });
});
