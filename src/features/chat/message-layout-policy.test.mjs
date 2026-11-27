import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { continuesMessageGroup, messageBubbleRadiusClass, messageRowSpacingClass } from "./message-layout-policy.ts";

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

test("the final row has no artificial trailing gap", () => {
  assert.equal(messageRowSpacingClass(message("Vitor Hugo"), undefined), "pb-0");
});

test("incoming bubbles keep the small left-side corner tip", () => {
  assert.equal(messageBubbleRadiusClass(false, false, false), "rounded-tl-sm");
  assert.equal(messageBubbleRadiusClass(false, false, true), "rounded-tl-sm");
  assert.equal(messageBubbleRadiusClass(false, true, true), "rounded-tl-sm");
  assert.equal(messageBubbleRadiusClass(false, true, false), "rounded-tl-sm");
});

test("outgoing grouped bubbles flatten only the joined right corners", () => {
  assert.equal(messageBubbleRadiusClass(true, false, false), "");
  assert.equal(messageBubbleRadiusClass(true, false, true), "rounded-br-none");
  assert.equal(messageBubbleRadiusClass(true, true, true), "rounded-tr-none rounded-br-none");
  assert.equal(messageBubbleRadiusClass(true, true, false), "rounded-tr-none");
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
