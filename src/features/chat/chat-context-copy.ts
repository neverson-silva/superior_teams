const copy = {
  "pt-BR": {
    actionsFor: (name: string) => `Ações para ${name}`,
    activeMeeting: "Reunião em andamento",
    openWindow: "Abrir em uma nova janela",
    markRead: "Marcar como lida",
    markUnread: "Marcar como não lida",
    moveToSection: "Mover para a seção",
    newSection: "Nova seção",
    unmute: "Desativar mudo",
    mute: "Ativar mudo",
    loadingMute: "Consultando notificações…",
    notifyWhenAvailable: "Notificar quando disponível",
    stopAvailabilityNotifications: "Parar notificações de disponibilidade",
    manageApps: "Gerenciar aplicativos",
    workflows: "Definir fluxos de trabalho",
    copyLink: "Copiar link",
    removeHistory: "Remover histórico de chats",
    hide: "Ocultar",
    removeHistoryConfirm: (name: string) => `Remover o histórico de “${name}” deste chat? Essa ação também limpa o histórico no Teams.`,
    availabilityFollowStorageError: "Não foi possível salvar a preferência de disponibilidade neste dispositivo.",
    notificationTitle: "Pessoa disponível no Teams",
    notificationBody: (name: string) => `${name} está disponível para conversar.`,
  },
  en: {
    actionsFor: (name: string) => `Actions for ${name}`,
    activeMeeting: "Meeting in progress",
    openWindow: "Open in a new window",
    markRead: "Mark as read",
    markUnread: "Mark as unread",
    moveToSection: "Move to section",
    newSection: "New section",
    unmute: "Turn off mute",
    mute: "Mute",
    loadingMute: "Checking notifications…",
    notifyWhenAvailable: "Notify when available",
    stopAvailabilityNotifications: "Stop availability notifications",
    manageApps: "Manage apps",
    workflows: "Set up workflows",
    copyLink: "Copy link",
    removeHistory: "Remove chat history",
    hide: "Hide",
    removeHistoryConfirm: (name: string) => `Remove the history for “${name}” from this chat? This also clears the history in Teams.`,
    availabilityFollowStorageError: "This device could not save the availability notification preference.",
    notificationTitle: "Person available in Teams",
    notificationBody: (name: string) => `${name} is available to chat.`,
  },
} as const;

export type ChatContextCopy = (typeof copy)[keyof typeof copy];

export function chatContextCopy(locale?: string): ChatContextCopy {
  const language = (locale ?? (typeof navigator === "undefined" ? "en" : navigator.language)).toLowerCase();
  return language.startsWith("pt") ? copy["pt-BR"] : copy.en;
}
