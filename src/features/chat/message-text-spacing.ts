/** Preserve authored whitespace and discard lines made only of invisible controls. */
export function normalizeMessageTextSpacing(text: string) {
  const normalized = text.replace(/\r\n?|[\u000b\u000c\u0085\u2028\u2029]/g, "\n");
  if (!/[\u0000-\u0008\u000e-\u001f\u007f-\u009f\p{Cf}\u034f]/u.test(normalized)) return normalized;
  return normalized.split("\n").filter((line) =>
    /^[\p{Zs}\t]*$/u.test(line) || /[^\s\p{Cc}\p{Cf}\u034f]/u.test(line),
  ).join("\n");
}

/** Remove only whitespace-only lines at a semantic block boundary.
 * Internal blank paragraphs and indentation on the first content line stay intact.
 */
export function trimMessageBoundaryBlankLines(text: string, edge: "start" | "end") {
  let normalized = normalizeMessageTextSpacing(text);
  if (edge === "start") {
    while (true) {
      const newline = normalized.indexOf("\n");
      if (newline < 0 || !/^[\p{Zs}\t]*$/u.test(normalized.slice(0, newline))) break;
      normalized = normalized.slice(newline + 1);
    }
    return normalized;
  }

  while (true) {
    const newline = normalized.lastIndexOf("\n");
    if (newline < 0 || !/^[\p{Zs}\t]*$/u.test(normalized.slice(newline + 1))) break;
    normalized = normalized.slice(0, newline);
  }
  return normalized;
}
