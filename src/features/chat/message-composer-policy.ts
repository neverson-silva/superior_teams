const composerImageTypes = ["image/png", "image/jpeg", "image/gif", "image/webp"];

export const composerImageAccept = composerImageTypes.join(",");

export function isSupportedComposerImage(file: File) {
  return composerImageTypes.includes(file.type);
}

export function clipboardComposerImages(clipboard: Pick<DataTransfer, "getData" | "files" | "items">) {
  // Preserve native text insertion when the clipboard offers a text representation.
  if (clipboard.getData("text/plain")) return [];

  const files = Array.from(clipboard.files).filter((file) => file.type.startsWith("image/"));
  if (files.length) return files;

  return Array.from(clipboard.items).flatMap((item) => {
    const file = item.kind === "file" && item.type.startsWith("image/") ? item.getAsFile() : null;
    return file ? [file] : [];
  });
}

export function canSubmitWithEnter(shiftKey: boolean, isComposing: boolean, keyCode: number) {
  return !shiftKey && !isComposing && keyCode !== 229;
}
