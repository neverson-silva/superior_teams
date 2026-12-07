import type { Message } from "./ChatScreen";
import type { MessageBlock } from "./MessageContentView";

function collectMessageText(blocks: MessageBlock[]): string[] {
  return blocks.flatMap((block) => {
    if (block.kind === "list") return block.items.flatMap((item) => collectMessageText(item.blocks));
    if (block.kind === "text") return [block.text];
    return [];
  });
}

export function externalTranslationText(message: Pick<Message, "body" | "content" | "deliveryState">) {
  if (message.deliveryState !== "sent") return null;
  const blocks = message.content?.blocks;
  const text = blocks?.length ? collectMessageText(blocks).join("\n") : message.body;
  const prose = text.replace(/(?:https?:\/\/|www\.)[^\s<>"']+/gi, " ").trim();
  return /\p{L}/u.test(prose) ? prose : null;
}
