import assert from "node:assert/strict";
import test from "node:test";
import { formatMessagePreview, formatMessagePreviewContent } from "./message-preview.ts";
import { formatMessage } from "../../i18n/format.ts";
import { useLocaleStore } from "../../i18n/locale.ts";

useLocaleStore.setState({ locale: "pt-BR" });

function message(overrides = {}) {
  return {
    body: "",
    deliveryState: "sent",
    isMine: false,
    senderName: "Ana",
    content: { blocks: [], attachments: [] },
    ...overrides,
  };
}

test("reply preview uses the reply content and omits the quoted message", () => {
  assert.equal(formatMessagePreview(message({
    isMine: true,
    body: "quoted text only",
    content: { blocks: [
      { kind: "quote", messageId: "m0", senderName: "João", time: null, preview: "quoted text only" },
      { kind: "text", text: "Sim, vou revisar agora." },
    ], attachments: [] },
  })), "Você: Sim, vou revisar agora.");
});

test("inline image and its Graph attachment metadata produce one image label", () => {
  assert.equal(formatMessagePreview(message({
    content: {
      blocks: [{ kind: "image", source: { kind: "unavailable" }, alt: "", width: null, height: null }],
      attachments: [{ contentType: "image/png", name: "inline.png" }],
    },
  })), "Ana: Enviou uma imagem");
});

test("custom emojis keep their shortcode in the preview instead of an image count", () => {
  const emoji = { kind: "image", inlineEmoji: true, source: { kind: "unavailable" }, alt: "sample-emoji", width: null, height: null };
  assert.equal(formatMessagePreview(message({
    isMine: true,
    content: { blocks: [emoji, emoji], attachments: [] },
  })), "Você: :sample-emoji: :sample-emoji:");
});

test("keeps the original content order across text, code, and image blocks", () => {
  assert.equal(formatMessagePreview(message({
    isMine: true,
    content: {
      blocks: [
        { kind: "text", text: "antes" },
        { kind: "code", language: "text", code: "x" },
        { kind: "image", source: { kind: "unavailable" }, alt: "", width: null, height: null },
        { kind: "text", text: "depois" },
      ],
      attachments: [],
    },
  })), "Você: antes Bloco de código Enviou uma imagem depois");
});

test("media preview counts the larger source instead of duplicating block metadata", () => {
  assert.equal(formatMessagePreview(message({
    content: {
      blocks: [
        { kind: "image", source: { kind: "unavailable" }, alt: "", width: null, height: null },
        { kind: "image", source: { kind: "unavailable" }, alt: "", width: null, height: null },
      ],
      attachments: [
        { contentType: "image/png", name: "one.png" },
        { contentType: "video/mp4", name: "clip.mp4" },
        { contentType: "reference", name: "sheet.xlsx" },
        { contentType: "application/vnd.microsoft.card.adaptive" },
      ],
    },
  })), "Ana: Enviou 2 imagens Enviou um vídeo · Enviou um arquivo · Compartilhou um cartão");
});

test("system and deleted messages keep their own preview rules", () => {
  assert.equal(formatMessagePreview(message({
    deliveryState: "system",
    isMine: true,
    body: "A conversa foi renomeada",
  })), "A conversa foi renomeada");
  assert.equal(formatMessagePreview(message({ deliveryState: "deleted", body: "" })), "Essa mensagem foi excluída");
});

test("does not invent a preview when content is unavailable and summarizes a standalone link", () => {
  assert.equal(formatMessagePreview(message()), "");
  assert.equal(formatMessagePreview(message({ body: "https://www.youtube.com/watch?v=abc123" })), "Ana: Compartilhou um link");
  assert.equal(formatMessagePreview(message({ isMine: true, body: "https://www.youtube.com/watch?v=abc123" })), "Você: Compartilhou um link");
});

test("pinned previews use the message content without repeating the separately displayed author", () => {
  const block = { kind: "image", source: { kind: "unavailable" }, alt: "", width: null, height: null };
  const pin = message({ isMine: true, content: { blocks: [block], attachments: [] } });
  assert.equal(formatMessagePreviewContent(pin, formatMessage), "Enviou uma imagem");
  assert.equal(formatMessagePreviewContent(message(), formatMessage), "");
});
