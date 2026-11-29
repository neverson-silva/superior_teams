import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { continuesMessageGroup, latestSentMessageId, messageBubbleRadiusClass, messageRowSpacingClass } from "./message-layout-policy.ts";

const message = (senderName, overrides = {}) => ({
  senderId: senderName.toLowerCase().replaceAll(" ", "-"),
  senderName,
  createdAt: "2026-11-20T10:00:00-03:00",
  isMine: false,
  deliveryState: "sent",
  ...overrides,
});

test("same-author rows share a group and use the semantic grouped-message gap", () => {
  const first = message("Vitor Hugo", { senderId: "vitor" });
  const continuation = message("Vitor Hugo", { senderId: "vitor", createdAt: "2026-11-20T10:01:00-03:00" });
  assert.equal(continuesMessageGroup(first, continuation), true);
  assert.equal(messageRowSpacingClass(first, continuation), "pb-chat-message-group");
});

test("author changes always open a group, including same-minute A to B to A", () => {
  const a1 = message("Vitor Hugo", { senderId: "vitor" });
  const b = message("Robert", { senderId: "robert" });
  const a2 = message("Vitor Hugo", { senderId: "vitor" });
  for (const [previous, next] of [[a1, b], [b, a2]]) {
    assert.equal(continuesMessageGroup(previous, next), false);
    assert.equal(messageRowSpacingClass(previous, next), "pb-chat-message-section");
  }
});

test("private-chat same-author continuations use the semantic grouped-message gap", () => {
  const first = message("Neverson", { isMine: true, senderId: "me" });
  const next = message("Neverson", { isMine: true, senderId: "me", createdAt: "2026-11-20T10:02:00-03:00" });
  assert.equal(messageRowSpacingClass(first, next), "pb-chat-message-group");
});

test("date changes and system events break a message group", () => {
  const first = message("Vitor Hugo", { senderId: "vitor" });
  const nextDay = message("Vitor Hugo", { senderId: "vitor", createdAt: "2026-11-21T10:00:00-03:00" });
  const system = message("", { deliveryState: "system" });
  assert.equal(messageRowSpacingClass(first, nextDay), "pb-chat-message-section");
  assert.equal(messageRowSpacingClass(first, system), "pb-chat-event-transition");
});

test("grouping compares normalized author identities and rejects blank identities and reversed order", () => {
  const first = message("Antigo nome", { senderId: "8:orgid:ANA" });
  assert.equal(continuesMessageGroup(first, message("Novo nome", { senderId: "ana" })), true);
  assert.equal(continuesMessageGroup(first, message("Antigo nome", { senderId: "another-ana" })), false);
  const anonymous = message("", { senderId: null });
  assert.equal(continuesMessageGroup(anonymous, anonymous), false);
  assert.equal(continuesMessageGroup(first, { ...first, createdAt: "2026-11-20T09:59:59-03:00" }), false);
  assert.equal(continuesMessageGroup(first, { ...first, createdAt: "2026-11-20T10:05:01-03:00" }), false);
  assert.equal(continuesMessageGroup(first, { ...first, deliveryState: "deleted" }), false);
});

test("the final row has no artificial trailing gap", () => {
  assert.equal(messageRowSpacingClass(message("Vitor Hugo"), undefined), "pb-0");
});

test("incoming bubbles square only the top-left corner even when grouped", () => {
  assert.equal(messageBubbleRadiusClass(false, false), "rounded-tl-none!");
  assert.equal(messageBubbleRadiusClass(false, true), "rounded-tl-none!");
});

test("only the latest confirmed own send in a complete recent window has a sent badge", () => {
  const sent = (isMine, chatId = "chat") => ({ isMine, chatId, deliveryState: "sent" });
  const cursors = ["1", "2", "3", "local:pending", "local:failed"].map((id) => ({ id }));
  const records = new Map([
    ["1", sent(true)], ["2", sent(true)], ["3", sent(false)],
    ["local:pending", { ...sent(true), deliveryState: "pending" }],
    ["local:failed", { ...sent(true), deliveryState: "failed" }],
  ]);
  assert.equal(latestSentMessageId(cursors, records, "chat", false), "2");
  assert.equal(latestSentMessageId(cursors, records, "chat", true), null);
  assert.equal(latestSentMessageId(cursors, records, "other", false), null);
  records.delete("3");
  assert.equal(latestSentMessageId(cursors, records, "chat", false), null);
});

test("outgoing bubbles square the top-right corner and preserve the previous bottom grouping rule", () => {
  assert.equal(messageBubbleRadiusClass(true, false), "rounded-tr-none!");
  assert.equal(messageBubbleRadiusClass(true, true), "rounded-tr-none! rounded-br-none");
});

test("chat bubble tokens match the measured Teams web group-chat sample", async () => {
  const styles = await readFile(new URL("../../styles.css", import.meta.url), "utf8");
  for (const [token, value] of [
    ["--text-chat-body", "14px"],
    ["--text-chat-body--line-height", "20px"],
    ["--radius-chat-message", "6px"],
    ["--spacing-chat-message-inline", "15px"],
    ["--spacing-chat-message-top", "6px"],
    ["--spacing-chat-message-bottom", "8px"],
    ["--spacing-chat-message-group", "2px"],
    ["--message-incoming-text", "#FFFFFF"],
  ]) {
    assert.match(styles, new RegExp(`${token}:\\s*${value.replaceAll(".", "\\.")}\\s*;`));
  }
});
