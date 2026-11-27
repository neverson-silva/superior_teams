import assert from "node:assert/strict";
import test from "node:test";
import {
  mergeMessageCursors,
  mergeBoundedMessageRecords,
  stableMessageRenderKey,
  transitionMessageScroll,
} from "./message-scroll-policy.ts";

test("chat open positions once, then follows only while in latest mode", () => {
  let mode = transitionMessageScroll("READING_HISTORY", "OPEN_CHAT");
  assert.equal(mode, "INITIALIZING");
  mode = transitionMessageScroll(mode, "INITIAL_POSITIONED");
  assert.equal(mode, "FOLLOWING_LATEST");
  assert.equal(transitionMessageScroll(mode, "JUMP_TO_LATEST"), "FOLLOWING_LATEST");
});

test("manual scrolling into history disables following until the user returns to the bottom", () => {
  let mode = transitionMessageScroll("FOLLOWING_LATEST", "USER_SCROLL");
  mode = transitionMessageScroll(mode, "SCROLL_POSITION_CHANGED", 101);
  assert.equal(mode, "READING_HISTORY");
  mode = transitionMessageScroll(mode, "SCROLL_POSITION_CHANGED", 64);
  assert.equal(mode, "FOLLOWING_LATEST");
});

test("older-page anchor restoration returns to reading history without re-enabling follow", () => {
  let mode = transitionMessageScroll("READING_HISTORY", "BEGIN_ANCHOR_RESTORE");
  assert.equal(mode, "RESTORING_ANCHOR");
  mode = transitionMessageScroll(mode, "ANCHOR_RESTORED");
  assert.equal(mode, "READING_HISTORY");
});

test("large message windows merge by stable id and preserve chronological order", () => {
  const original = Array.from({ length: 10_000 }, (_, index) => ({
    id: `message-${index}`,
    createdAt: new Date(index * 1000).toISOString(),
  }));
  const merged = mergeMessageCursors(original, [
    { id: "message-5", createdAt: new Date(5_000).toISOString() },
    { id: "message-new", createdAt: new Date(10_001_000).toISOString() },
  ]);
  assert.equal(merged.length, 10_001);
  assert.equal(new Set(merged.map(({ id }) => id)).size, merged.length);
  assert.equal(merged[0].id, "message-0");
  assert.equal(merged.at(-1).id, "message-new");
});

test("visible records remain available while a new SQLite window is hydrating and cache stays bounded", () => {
  const existing = new Map(Array.from({ length: 80 }, (_, index) => [`message-${index}`, { id: `message-${index}` }]));
  const visible = ["message-79", "message-80"];
  const merged = mergeBoundedMessageRecords(existing, [{ id: "message-80", body: "loaded" }], visible, 80);
  assert.equal(merged.has("message-79"), true);
  assert.equal(merged.get("message-80")?.body, "loaded");
  assert.equal(merged.size, 80);
});

test("an optimistic message keeps one React/virtualizer key when the server id replaces it", () => {
  const aliases = new Map([["server-1", "local:request-1"]]);
  assert.equal(stableMessageRenderKey("chat-1", "local:request-1", aliases), JSON.stringify(["chat-1", "local:request-1"]));
  assert.equal(stableMessageRenderKey("chat-1", "server-1", aliases), JSON.stringify(["chat-1", "local:request-1"]));
});

test("message IDs reused by another conversation never share a virtual height key", () => {
  const aliases = new Map();
  assert.notEqual(
    stableMessageRenderKey("chat-1", "message-42", aliases),
    stableMessageRenderKey("chat-2", "message-42", aliases),
  );
});
