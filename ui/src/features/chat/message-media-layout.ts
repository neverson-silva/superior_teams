type ImageSize = { width: number; height: number };
type ImageMetadata = { width?: number | null; height?: number | null };
export type MessageImageLayout = "single" | "gallery" | "sticker";

const previewLimits: Record<MessageImageLayout, ImageSize> = {
  single: { width: 320, height: 240 },
  gallery: { width: 128, height: 112 },
  sticker: { width: 120, height: 120 },
};

const loadingSizes: Record<MessageImageLayout, ImageSize> = {
  single: { width: 224, height: 126 },
  gallery: { width: 112, height: 84 },
  sticker: { width: 96, height: 96 },
};

function isValidDimension(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

export function messageImagePreviewSize(layout: MessageImageLayout, metadata: ImageMetadata): ImageSize {
  const { width, height } = metadata;
  if (!isValidDimension(width) || !isValidDimension(height)) return loadingSizes[layout];

  const limit = previewLimits[layout];
  const scale = Math.min(1, limit.width / width, limit.height / height);
  return { width: width * scale, height: height * scale };
}

export function isTeamsStickerSource(source: { kind: string; url?: string }) {
  // This is the sticker asset path already accepted by the native media cache.
  if (source.kind !== "teams" || !source.url) return false;
  try {
    const url = new URL(source.url);
    return url.hostname === "statics.teams.cdn.office.net" && url.pathname.startsWith("/evergreen-assets/stickerassets/");
  } catch {
    return false;
  }
}
