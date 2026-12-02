export type StartupStage =
  | "restoring-session"
  | "confirming-account"
  | "connecting-microsoft"
  | "syncing-catalog"
  | "syncing-messages"
  | "opening-saved-chats"
  | "preparing-window"
  | "waiting-for-window"
  | "retrying"
  | "startup-timeout"
  | "startup-error"
  | "needs-auth";
