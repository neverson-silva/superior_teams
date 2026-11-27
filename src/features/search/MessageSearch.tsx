import { invoke } from "@tauri-apps/api/core";
import { LoaderCircle, Search } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent as ReactKeyboardEvent } from "react";

type AuthStatus = "checking" | "authenticated" | "needs-attention" | "anonymous";
type SearchResult = {
  messageId: string;
  chatId: string;
  summary: string;
  senderName: string;
  createdAt: string | null;
};
type SearchPage = { items: SearchResult[]; nextOffset: number | null };

function errorMessage(error: unknown) {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
    return error.message;
  }
  if (typeof error === "string") {
    try {
      const parsed = JSON.parse(error) as { message?: string };
      if (parsed.message) return parsed.message;
    } catch { /* Tauri can return a plain error string. */ }
    return error;
  }
  return "Não foi possível buscar mensagens no Microsoft Graph.";
}

function formatTimestamp(value: string | null) {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat("pt-BR", {
    day: "2-digit",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function MessageSearch({
  authStatus,
  onOpenConversation,
}: {
  authStatus: AuthStatus;
  onOpenConversation: (chatId: string) => void;
}) {
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<SearchResult[]>([]);
  const [nextOffset, setNextOffset] = useState<number | null>(null);
  const [issue, setIssue] = useState("");
  const [isOpen, setIsOpen] = useState(false);
  const [isLoading, setIsLoading] = useState(false);
  const requestId = useRef(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const handleShortcut = (event: globalThis.KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLocaleLowerCase() === "e") {
        event.preventDefault();
        inputRef.current?.focus();
        setIsOpen(true);
      }
    };
    window.addEventListener("keydown", handleShortcut);
    return () => {
      requestId.current += 1;
      window.removeEventListener("keydown", handleShortcut);
    };
  }, []);

  useEffect(() => {
    requestId.current += 1;
    setIsLoading(false);
    if (authStatus !== "authenticated") {
      setItems([]);
      setNextOffset(null);
    }
  }, [authStatus]);

  const closeSearch = () => {
    requestId.current += 1;
    setIsLoading(false);
    setIsOpen(false);
  };

  const search = async (offset = 0) => {
    const normalized = query.trim();
    const currentRequest = ++requestId.current;
    setIsOpen(true);
    setIssue("");
    setIsLoading(false);
    if (offset === 0) {
      setItems([]);
      setNextOffset(null);
    }
    if (authStatus !== "authenticated") {
      setItems([]);
      setNextOffset(null);
      setIssue(authStatus === "needs-attention"
        ? "Entre novamente no Teams antes de buscar mensagens."
        : "Aguarde a verificação da sessão do Teams para buscar mensagens.");
      return;
    }
    if (normalized.length < 2) {
      setItems([]);
      setNextOffset(null);
      setIssue("Digite pelo menos 2 caracteres para buscar mensagens.");
      return;
    }

    setIsLoading(true);
    try {
      const page = await invoke<SearchPage>("search_chat_messages", { query: normalized, offset });
          if (currentRequest !== requestId.current) return;
      setItems((current) => offset === 0 ? page.items : [...current, ...page.items]);
      setNextOffset(page.nextOffset);
    } catch (error) {
      if (currentRequest !== requestId.current) return;
      setIssue(errorMessage(error));
      if (offset === 0) setItems([]);
      setNextOffset(null);
    } finally {
      if (currentRequest === requestId.current) setIsLoading(false);
    }
  };

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    void search();
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      closeSearch();
    }
  };

  return (
    <div className="relative w-[min(620px,calc(100vw-540px))] min-w-[320px] max-[900px]:w-[min(460px,calc(100vw-540px))] max-[900px]:min-w-[240px] max-[680px]:w-full max-[680px]:min-w-0" onBlurCapture={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) closeSearch();
      }}>
      <form className="m-0 flex h-8 w-full min-w-[320px] items-center gap-[10px] rounded-lg border border-line bg-global-search-background px-3 text-muted max-[900px]:min-w-[240px] max-[900px]:px-[9px] max-[680px]:ml-0 max-[680px]:w-full max-[680px]:min-w-0" role="search" onSubmit={submit}>
        <Search size={18} aria-hidden="true" />
        <input
          ref={inputRef}
          type="search"
          value={query}
          onChange={(event) => {
            requestId.current += 1;
            setIsLoading(false);
            setItems([]);
            setNextOffset(null);
            setIssue("");
            setQuery(event.target.value);
          }}
          onFocus={() => setIsOpen(true)}
          onKeyDown={handleKeyDown}
          placeholder="Pesquisar mensagens (⌘ E)"
          aria-label="Pesquisar mensagens no Teams"
          aria-expanded={isOpen}
          aria-controls="teams-message-search-results"
          className="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-app-text outline-none placeholder:text-muted"
        />
        <kbd className="text-[11px] text-muted-2 max-[680px]:hidden">⌘ E</kbd>
      </form>
      {isOpen && (
        <section
          id="teams-message-search-results"
          className="absolute left-0 top-full z-50 mt-2 max-h-[min(70vh,560px)] w-full overflow-y-auto rounded-xl border border-line bg-surface-1 p-2 text-app-text shadow-xl"
          role="dialog"
          aria-label="Resultados da busca de mensagens"
        >
          <header className="flex items-center justify-between gap-3 px-2 py-1.5">
            <span className="text-xs font-semibold text-muted">Mensagens do Teams</span>
            <span className="text-xs text-muted">Busca Microsoft Graph</span>
          </header>
          {issue && <p className="mx-1 my-2 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-warning" role="alert">{issue}</p>}
          {isLoading && items.length === 0 && <p className="flex items-center gap-2 px-3 py-4 text-sm text-muted" role="status"><LoaderCircle className="animate-spin" size={15} /> Buscando mensagens…</p>}
          {!isLoading && !issue && items.length === 0 && <p className="px-3 py-4 text-sm text-muted">Digite e pressione Enter para buscar em suas mensagens.</p>}
          <ul className="flex flex-col gap-1">
            {items.map((item) => (
              <li key={`${item.chatId}:${item.messageId}`}>
                <button
                  className="flex w-full flex-col gap-1 rounded-lg px-3 py-2.5 text-left transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-brand-bright"
                  type="button"
                  onClick={() => { closeSearch(); onOpenConversation(item.chatId); }}
                >
                  <span className="flex w-full items-center justify-between gap-3 text-xs">
                    <b className="truncate text-app-text">{item.senderName}</b>
                    <time className="shrink-0 text-muted">{formatTimestamp(item.createdAt)}</time>
                  </span>
                  <span className="line-clamp-2 w-full text-sm text-muted">{item.summary || "Mensagem sem prévia disponível."}</span>
                </button>
              </li>
            ))}
          </ul>
          {isLoading && items.length > 0 && <p className="px-3 py-2 text-xs text-muted" role="status">Carregando mais resultados…</p>}
          {nextOffset !== null && !isLoading && (
            <button className="mt-1 min-h-9 w-full rounded-md px-3 text-sm font-medium text-brand-bright transition-colors hover:bg-surface-2" type="button" onClick={() => void search(nextOffset)}>
              Carregar mais resultados
            </button>
          )}
          {!isLoading && !issue && items.length > 0 && nextOffset === null && <p className="px-3 py-2 text-xs text-muted">Fim dos resultados desta busca.</p>}
        </section>
      )}
    </div>
  );
}
