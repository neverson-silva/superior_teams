import assert from "node:assert/strict";
import test from "node:test";
import { isTeamsStickerSource, messageImagePreviewSize } from "./message-media-layout.ts";

test("single media fits both bounds and preserves the original proportions", () => {
  const landscape = messageImagePreviewSize("single", { width: 640, height: 360 });
  assert.deepEqual(landscape, { width: 320, height: 180 });
  assert.deepEqual(messageImagePreviewSize("single", { width: 450, height: 900 }), { width: 120, height: 240 });
  assert.deepEqual(messageImagePreviewSize("single", { width: 34, height: 20 }), { width: 34, height: 20 });
});

test("gallery thumbnails are compact without enlarging small images", () => {
  assert.deepEqual(messageImagePreviewSize("gallery", { width: 640, height: 360 }), { width: 128, height: 72 });
  assert.deepEqual(messageImagePreviewSize("gallery", { width: 450, height: 900 }), { width: 56, height: 112 });
  assert.deepEqual(messageImagePreviewSize("gallery", { width: 34, height: 20 }), { width: 34, height: 20 });
});

test("loading reserves dimensions for incomplete or malformed metadata", () => {
  const placeholder = { width: 224, height: 126 };
  assert.deepEqual(messageImagePreviewSize("single", {}), placeholder);
  assert.deepEqual(messageImagePreviewSize("single", { width: 640, height: null }), placeholder);
  assert.deepEqual(messageImagePreviewSize("single", { width: Number.NaN, height: 16 }), placeholder);
  assert.deepEqual(messageImagePreviewSize("single", { width: 40, height: 0 }), placeholder);
  assert.deepEqual(messageImagePreviewSize("gallery", {}), { width: 112, height: 84 });
});

test("the sticker policy matches the Teams sticker asset path only", () => {
  const sticker = "https://statics.teams.cdn.office.net/evergreen-assets/stickerassets/set/sample.gif?v=5";
  assert.equal(isTeamsStickerSource({ kind: "teams", url: sticker }), true);
  assert.equal(isTeamsStickerSource({ kind: "public", url: sticker }), false);
  assert.equal(isTeamsStickerSource({ kind: "teams", url: sticker.replace(".net/", ".net.example/") }), false);
  assert.equal(isTeamsStickerSource({ kind: "teams", url: sticker.replace("stickerassets", "customemoji") }), false);
  assert.equal(isTeamsStickerSource({ kind: "teams", url: "invalid" }), false);
  assert.deepEqual(messageImagePreviewSize("sticker", { width: 300, height: 200 }), { width: 120, height: 80 });
});
