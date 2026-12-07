import assert from "node:assert/strict";
import test from "node:test";
import { chatUiStyles } from "./chat-ui-styles.ts";
import { canSubmitWithEnter, clipboardComposerImages, composerImageAccept, isSupportedComposerImage } from "./message-composer-policy.ts";

const image = new File(["image"], "clipboard.png", { type: "image/png" });
const text = new File(["text"], "document.txt", { type: "text/plain" });

function clipboard({ plainText = "", files = [], items = [] } = {}) {
  return { getData: (type) => type === "text/plain" ? plainText : "", files, items };
}

test("plain Enter submits while Shift+Enter and IME stay in the editor", () => {
  assert.equal(canSubmitWithEnter(false, false, 13), true);
  assert.equal(canSubmitWithEnter(true, false, 13), false);
  assert.equal(canSubmitWithEnter(false, true, 13), false);
  assert.equal(canSubmitWithEnter(false, false, 229), false);
});

test("clipboard text stays with the native editor even if an image representation is available", () => {
  assert.deepEqual(clipboardComposerImages(clipboard({ plainText: "hello", files: [image] })), []);
});

test("image-only clipboard files go to the image attachment flow without duplicate item representations", () => {
  const items = [{ kind: "file", type: image.type, getAsFile: () => image }];
  assert.deepEqual(clipboardComposerImages(clipboard({ files: [text, image], items })), [image]);
});

test("image-only clipboard items work when the native clipboard provides no FileList", () => {
  const items = [
    { kind: "string", type: "text/html", getAsFile: () => null },
    { kind: "file", type: text.type, getAsFile: () => text },
    { kind: "file", type: image.type, getAsFile: () => image },
  ];
  assert.deepEqual(clipboardComposerImages(clipboard({ items })), [image]);
});

test("pasted and selected images share the same supported media types", () => {
  for (const type of composerImageAccept.split(",")) {
    assert.equal(isSupportedComposerImage(new File([], "image", { type })), true);
  }
  assert.equal(isSupportedComposerImage(new File([], "image.svg", { type: "image/svg+xml" })), false);
  assert.equal(isSupportedComposerImage(text), false);
});

test("editor focus reveals a positioned indicator without a border width change", () => {
  const classes = chatUiStyles.composer.form.split(/\s+/);
  assert.ok(classes.includes("after:absolute"));
  assert.ok(classes.includes("after:opacity-0"));
  assert.ok(classes.includes("has-[textarea:focus]:after:opacity-100"));
  assert.ok(classes.includes("motion-reduce:after:transition-none"));
  assert.ok(!classes.some((className) => /focus-within|focus.*border/.test(className)));
});
