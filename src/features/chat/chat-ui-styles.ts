/** Shared Tailwind v4 class groups for the conversation surface.
 * Keep these presentation-only: virtual row sizing and interaction state stay
 * owned by the existing React components and layout policies.
 */
export const chatUiStyles = {
  conversationLayout: {
    shell: "relative grid h-full min-h-0 w-full grid-cols-[var(--chat-list-width)_var(--chat-list-divider-width)_minmax(400px,1fr)_var(--call-pane-width)] overflow-hidden bg-app-bg transition-[grid-template-columns] duration-300 ease-in-out motion-reduce:transition-none max-[1250px]:grid-cols-[var(--chat-list-width)_var(--chat-list-divider-width)_minmax(360px,1fr)] max-[900px]:grid-cols-[var(--chat-list-width)_var(--chat-list-divider-width)_minmax(310px,1fr)] max-[740px]:grid-cols-[minmax(0,1fr)]",
    pane: "relative flex min-h-0 min-w-0 flex-col bg-surface-1",
    stream: "message-stream flex min-h-0 flex-1 flex-col overflow-y-auto overflow-anchor-none px-3 pt-2 pb-3 font-chat [scrollbar-color:var(--surface-3)_transparent] [scrollbar-width:thin] focus-visible:outline-2 focus-visible:outline-brand-bright",
    messageViewport: "mx-auto flex min-h-full w-full max-w-[1024px] min-w-0 flex-col px-4 sm:px-8",
    composerRow: "mx-auto grid w-full max-w-[1024px] shrink-0 grid-cols-1 px-4 sm:px-8 lg:w-[calc(100%-24px)] lg:grid-cols-[30px_minmax(0,1fr)] lg:gap-x-[9px]",
  },
  messageLayout: {
    incomingArticle: "group @container grid grid-cols-[30px_minmax(0,1fr)] grid-rows-[auto_auto] items-start gap-x-[9px]",
    outgoingArticle: "group @container flex justify-end",
    avatarCell: "col-start-1 row-start-2 pt-0.5",
    skippedAvatar: "col-start-1 row-start-2 h-avatar-chat w-avatar-chat shrink-0",
    incomingColumn: "relative col-start-2 row-start-2 flex min-w-0 max-w-[min(84%,800px)] flex-col items-start",
    outgoingColumn: "relative flex min-w-0 max-w-[min(84%,800px)] flex-col items-end",
    messageGroup: "group/message relative w-fit max-w-full",
    messageContent: "flex flex-col gap-1",
    virtualRow: "virtual-message-row absolute left-0 top-0 w-full",
    loadingVirtualRow: "virtual-message-row absolute left-0 top-0 w-full pb-1.5",
  },
  messageTypography: {
    senderHeader: "mb-chat-header-gap flex min-w-0 max-w-full flex-row items-baseline gap-2 text-chat-meta",
    senderName: "truncate text-chat-sender font-medium text-chat-message-sender",
    timestamp: "shrink-0 text-chat-meta text-muted",
    content: "min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]",
  },
  messageMetadata: {
    incomingHeader: "col-start-2 row-start-1",
    outgoingTime: "self-end text-chat-meta text-muted",
    sentState: "absolute -right-4 bottom-1 text-muted",
  },
  messageBubble: {
    incoming: "relative max-w-full rounded-chat-message border-0 bg-message-incoming px-chat-message-inline pt-chat-message-top pb-chat-message-bottom text-chat-body text-message-incoming-text [&_p]:m-0",
    mediaOnly: "relative w-fit max-w-full self-start border-0 bg-transparent p-0",
    bodyStack: "flex flex-col gap-1",
  },
  systemEvents: {
    row: "flex w-full min-w-0 items-center justify-start gap-2 py-0.5 text-left text-chat-event text-chat-event-text",
    iconSlot: "flex w-[30px] shrink-0 justify-center",
    recordingRow: "flex w-full justify-start py-1 text-left",
    recordingCard: "w-full max-w-[min(100%,640px)] rounded-xl border border-line bg-surface-2 px-3 py-2.5",
  },
  dateSeparators: {
    day: "flex w-full items-center gap-2 before:h-px before:flex-1 before:bg-line before:content-[''] after:h-px after:flex-1 after:bg-line after:content-[''] [&>span]:rounded-full [&>span]:border [&>span]:border-line [&>span]:bg-surface-2 [&>span]:px-2.5 [&>span]:py-[5px] [&>span]:text-chat-meta",
  },
  dialogs: {
    header: "flex min-h-[68px] items-center gap-[11px] border-b border-line px-[15px] py-[13px]",
    title: "m-0 min-w-0 flex-1 text-sm font-semibold text-app-text",
    icon: "grid size-8 shrink-0 place-items-center rounded-md bg-brand-wash text-brand-bright [&>svg]:size-[17px]",
    form: "grid min-h-0 flex-1 gap-3 overflow-y-auto p-3",
    field: "grid min-w-0 gap-1.5 [&>span:first-child]:text-xs [&>span:first-child]:font-semibold [&>span:first-child]:text-app-text",
    input: "min-h-9 w-full min-w-0 rounded-md border border-line bg-surface-1 px-3 text-sm text-app-text outline-none placeholder:text-muted focus-visible:border-brand-bright focus-visible:ring-1 focus-visible:ring-brand-bright disabled:cursor-not-allowed disabled:opacity-60",
    textarea: "min-h-9 w-full min-w-0 resize-y rounded-md border border-line bg-surface-1 px-3 py-2 text-sm leading-5 text-app-text outline-none placeholder:text-muted focus-visible:border-brand-bright focus-visible:ring-1 focus-visible:ring-brand-bright disabled:cursor-not-allowed disabled:opacity-60",
    hint: "text-xs leading-relaxed text-muted",
    actions: "flex justify-end gap-2",
    cancel: "inline-flex min-h-[34px] cursor-pointer items-center justify-center rounded-[7px] border border-line bg-surface-2 px-3 text-xs text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-60",
    error: "rounded-md border border-new-chat-error-border bg-new-chat-error-background px-3 py-2 text-xs text-new-chat-error-color",
  },
  reactions: {
    toolbar: "pointer-events-none absolute bottom-full right-0 z-20 mb-1 flex h-9 items-center gap-0.5 rounded-lg border border-line bg-chat-menu-background px-1.5 text-app-text opacity-0 shadow-md transition-opacity duration-100 after:absolute after:-bottom-1 after:left-0 after:h-1 after:w-full after:content-[''] group-hover/message:pointer-events-auto group-hover/message:opacity-100 group-focus-within/message:pointer-events-auto group-focus-within/message:opacity-100 [@media(hover:none)]:pointer-events-auto [@media(hover:none)]:opacity-100",
    toolbarButton: "inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md leading-none transition-transform hover:scale-110 hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-50",
    row: "relative z-10 -mt-chat-reaction-overlap flex w-0 min-w-0",
    boundedList: "w-max max-w-[min(77cqw,800px)] shrink-0",
  },
  composer: {
    form: "relative col-start-1 mx-3 mb-2 flex shrink-0 flex-col overflow-visible rounded-md border border-line bg-composer-bg font-chat lg:col-start-2 lg:mx-0",
    actionButton: "inline-flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50",
    formatButton: "inline-flex size-7 shrink-0 items-center justify-center rounded-sm text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50",
    compactTextArea: "min-w-0 min-h-8 max-h-40 flex-1 resize-none overflow-y-hidden bg-transparent px-2 py-1.5 pr-40 text-sm leading-5 text-app-text outline-none placeholder:text-muted [&::-webkit-scrollbar]:hidden [scrollbar-width:none]",
    expandedTextArea: "min-h-24 max-h-40 w-full flex-1 resize-none bg-transparent px-2 py-2 text-sm leading-5 text-app-text outline-none placeholder:text-muted [&::-webkit-scrollbar]:hidden [scrollbar-width:none]",
    sendButton: "inline-flex size-9 shrink-0 cursor-pointer items-center justify-center rounded-md text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50",
  },
} as const;
