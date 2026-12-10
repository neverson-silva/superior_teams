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
  allDay: boolean;
  location: string | null;
};
export type GlobalSearchBootstrap = {
  people: GlobalSearchPerson[];
  recentSearches: string[];
  recentConversations: GlobalSearchConversation[];
};

export const globalSearchCategories: Array<{ id: GlobalSearchCategory }> = [
  { id: "all" },
  { id: "messages" },
  { id: "files" },
  { id: "people" },
  { id: "channels" },
  { id: "groups" },
  { id: "meetings" },
  { id: "images" },
];

export const flyoutSearchCategories = globalSearchCategories.filter(({ id }) =>
  id === "messages" || id === "files" || id === "channels" || id === "groups" || id === "meetings" || id === "images",
);
