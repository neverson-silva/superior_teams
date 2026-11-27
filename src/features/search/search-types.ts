export type GlobalSearchCategory =
  | "all"
  | "messages"
  | "files"
  | "people"
  | "channels"
  | "groups"
  | "meetings"
  | "images";

export type GlobalSearchPerson = { id: string; displayName: string };
export type GlobalSearchConversation = {
  id: string;
  title: string;
  chatType: string;
  preview: string;
  lastMessageAt: string | null;
};
export type GlobalSearchMessage = {
  messageId: string;
  chatId: string;
  chatTitle?: string;
  chatType?: string;
  summary: string;
  senderName: string;
  createdAt: string | null;
  isMine?: boolean;
  hasFiles?: boolean;
  hasImages?: boolean;
};
export type GlobalSearchCalendarEvent = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  location: string | null;
};
export type GlobalSearchBootstrap = {
  people: GlobalSearchPerson[];
  recentSearches: string[];
  recentConversations: GlobalSearchConversation[];
};

export const globalSearchCategories: Array<{ id: GlobalSearchCategory; label: string }> = [
  { id: "all", label: "Todas" },
  { id: "messages", label: "Mensagens" },
  { id: "files", label: "Arquivos" },
  { id: "people", label: "Pessoas" },
  { id: "channels", label: "Canais" },
  { id: "groups", label: "Chats em grupo" },
  { id: "meetings", label: "Reuniões" },
  { id: "images", label: "Imagens" },
];

export const flyoutSearchCategories = globalSearchCategories.filter(({ id }) =>
  id === "messages" || id === "files" || id === "channels" || id === "groups" || id === "meetings" || id === "images",
);
