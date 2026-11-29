import assert from "node:assert/strict";
import test from "node:test";
import { externalTranslationText } from "./message-translation.ts";

const message = (blocks, overrides = {}) => ({
  body: "",
  content: { blocks },
  deliveryState: "sent",
  ...overrides,
});

test("offers the external translator for prose without forwarding rich content or link URLs", () => {
  assert.equal(externalTranslationText(message([
    { kind: "text", text: "Prêt pour la révision ? https://example.org/a?q=private" },
    { kind: "link", text: "internal link", url: "https://example.org/another" },
    { kind: "quote", preview: "quoted text" },
    { kind: "code", code: "const answer = 42" },
  ])), "Prêt pour la révision ?");
});

test("does not offer translation for a bare link, an emoji or an unconfirmed send", () => {
  assert.equal(externalTranslationText(message([], { body: "https://example.org/hello" })), null);
  assert.equal(externalTranslationText(message([{ kind: "text", text: "☺️" }])), null);
  assert.equal(externalTranslationText(message([{ kind: "text", text: "Bonjour" }], { deliveryState: "pending" })), null);
});
