import test from "node:test";
import assert from "node:assert/strict";
import { normalizeMessageTextSpacing, trimMessageBoundaryBlankLines } from "./message-text-spacing.ts";

test("preserves blank paragraphs, indentation and spaces around inline content", () => {
  assert.equal(
    normalizeMessageTextSpacing("linha um \r\n\r\n\r\n  linha dois\n\tlinha três "),
    "linha um \n\n\n  linha dois\n\tlinha três ",
  );
});

test("removes lines containing only invisible format controls", () => {
  assert.equal(
    normalizeMessageTextSpacing("antes\n\u200e\u2066\n\u034f\ndepois"),
    "antes\ndepois",
  );
});

test("removes lines containing only control characters", () => {
  assert.equal(
    normalizeMessageTextSpacing("antes\n\u0000\n\u200b\ndepois"),
    "antes\ndepois",
  );
});

test("preserves joiners inside visible emoji text", () => {
  assert.equal(normalizeMessageTextSpacing("👩‍💻\nmensagem"), "👩‍💻\nmensagem");
});

test("trims whitespace-only source lines after a quote without leaving a blank rendered line", () => {
  assert.equal(trimMessageBoundaryBlankLines(" \nResposta", "start"), "Resposta");
  assert.equal(trimMessageBoundaryBlankLines("\t \n\u00a0\n  Resposta", "start"), "  Resposta");
  assert.equal(trimMessageBoundaryBlankLines("\r\n  Resposta", "start"), "  Resposta");
});

test("trims whitespace-only lines before a quote and is idempotent", () => {
  const normalized = trimMessageBoundaryBlankLines("Resposta\n \t\n", "end");
  assert.equal(normalized, "Resposta");
  assert.equal(trimMessageBoundaryBlankLines(normalized, "end"), normalized);
});

test("preserves internal paragraph spacing and indentation on content lines", () => {
  assert.equal(
    trimMessageBoundaryBlankLines(" \n  resposta\n\n  continuação", "start"),
    "  resposta\n\n  continuação",
  );
  assert.equal(
    trimMessageBoundaryBlankLines("parágrafo um\n\nparágrafo dois\n \t", "end"),
    "parágrafo um\n\nparágrafo dois",
  );
});
