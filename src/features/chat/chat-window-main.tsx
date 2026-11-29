import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type ComponentProps } from "react";
import { createRoot } from "react-dom/client";
import { ThemeProvider } from "../../components/ThemeProvider";
import { LocaleProvider, useLocale } from "../../i18n/LocaleProvider";
import { hydrateLocalePreference } from "../../i18n/locale";
import { readAppError } from "../../lib/app-error";
import { useAuthStore, type AuthIssue, type CurrentUserProfile } from "../../stores/auth.store";
import { bootstrapStartupDocument } from "../auth/startup-bootstrap";
import { ChatScreen } from "./ChatScreen";
import { UserProfileHoverProvider } from "./UserProfileHoverCard";
import { profileChatAccountId, sendQuickProfileMessage } from "./profile-chat";
import type { ChatStartupSnapshot } from "./chat-startup-sync";
import type { Conversation } from "./chat-types";
import "../../styles.css";

type DetachedChatSnapshot = { chat: Conversation; profile: CurrentUserProfile; authenticated: boolean };
type ChatScreenProps = ComponentProps<typeof ChatScreen>;

const chatId = new URLSearchParams(window.location.search).get("chat");

function DetachedChatWindow() {
  const { t } = useLocale();
  const [attempt, setAttempt] = useState(0);
  const [issue, setIssue] = useState<AuthIssue | null>(null);
  const [snapshot, setSnapshot] = useState<ChatStartupSnapshot | null>(null);
  const [profileRequest, setProfileRequest] = useState<ChatScreenProps["searchProfileRequest"]>(null);
  const [chatRequest, setChatRequest] = useState<ChatScreenProps["profileHoverActionRequest"]>(null);

  useEffect(() => {
    if (!chatId) return;
    let active = true;
    void invoke<DetachedChatSnapshot>("get_detached_chat_snapshot", { chatId }).then(({ chat, profile, authenticated }) => {
      if (!active) return;
      useAuthStore.setState({
        initialized: true,
        status: authenticated ? "authenticated" : "needs-attention",
        currentUserProfile: profile,
        profileReady: true,
        profileCacheSafe: true,
      });
      setSnapshot({
        selectedChatId: chat.id,
        conversations: { items: [chat], hasMore: false },
        localReadFailed: false,
        latestMessages: null,
        sections: null,
        cachedPresence: [],
      });
    }).catch((error: unknown) => {
      if (active) setIssue(readAppError(error));
    });
    return () => { active = false; };
  }, [attempt]);

  if (!chatId || !snapshot) {
    return <main className="grid h-full place-items-center bg-surface-1 px-6 text-app-text">
      <div className="flex flex-col items-center gap-3 text-center">
        <p role={issue || !chatId ? "alert" : "status"}>{issue?.message ?? t(chatId ? "chat-screen.loadingMessages" : "chat-screen.chatWindowFailed")}</p>
        {issue && <button type="button" className="cursor-pointer rounded-md border border-line bg-surface-2 px-3 py-1.5 hover:bg-surface-3" onClick={() => {
          setIssue(null);
          setAttempt((value) => value + 1);
        }}>{t("profile-hover.retry")}</button>}
      </div>
    </main>;
  }

  return <main className="h-full min-h-0 bg-app-bg font-sans">
    <UserProfileHoverProvider
      onShowMore={(person, view) => setProfileRequest({ person, view, requestId: crypto.randomUUID() })}
      onAction={(person) => setChatRequest({ person, accountId: profileChatAccountId(), requestId: crypto.randomUUID() })}
      onQuickMessage={sendQuickProfileMessage}
    >
      <ChatScreen
        detachedChatId={chatId}
        startupSnapshot={snapshot}
        mainWindowPresented
        searchProfileRequest={profileRequest}
        onSearchProfileRequestHandled={(requestId) => setProfileRequest((current) => current?.requestId === requestId ? null : current)}
        profileHoverActionRequest={chatRequest}
        onProfileHoverActionHandled={(requestId) => setChatRequest((current) => current?.requestId === requestId ? null : current)}
      />
    </UserProfileHoverProvider>
  </main>;
}

void hydrateLocalePreference();
bootstrapStartupDocument();
createRoot(document.getElementById("root")!).render(
  <LocaleProvider><ThemeProvider><DetachedChatWindow /></ThemeProvider></LocaleProvider>,
);
