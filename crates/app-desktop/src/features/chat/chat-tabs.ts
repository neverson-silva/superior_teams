import { invoke } from "@tauri-apps/api/core";

export type ChatTab = {
  id: string;
  displayName: string;
  appName: string | null;
  webUrl: string | null;
};

export function listChatTabs(chatId: string) {
  return invoke<ChatTab[]>("list_chat_tabs", { chatId });
}

export function removeChatTab(chatId: string, tabId: string) {
  return invoke<void>("delete_chat_tab", { chatId, tabId });
}

export function addChatWebsiteTab(chatId: string, displayName: string, websiteUrl: string) {
  return invoke<ChatTab>("add_chat_website_tab", { chatId, displayName, websiteUrl });
}

export function openChatTab(webUrl: string) {
  return invoke<void>("open_channel_tab", { webUrl });
}
