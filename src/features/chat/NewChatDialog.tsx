import { useEffect, useRef, useState, type FormEvent } from "react";
import { LoaderCircle, MessageSquarePlus, Users, X } from "lucide-react";
import { readAppError } from "../../lib/app-error";
import type { AuthIssue } from "../../stores/auth.store";
import type { DirectoryPerson } from "./chat-types";
import { UserProfileHoverTarget } from "./UserProfileHoverCard";
import { chatUiStyles } from "./chat-ui-styles";

type ChatKind = "oneOnOne" | "group";

export function NewChatDialog({
  isCreating,
  issue,
  searchPeople,
  onClose,
  onCreate,
}: {
  isCreating: boolean;
  issue: AuthIssue | null;
  searchPeople: (query: string) => Promise<DirectoryPerson[]>;
  onClose: () => void;
  onCreate: (recipients: string[], guestRecipients: string[], topic: string | null) => void;
}) {
  const dialogRef = useRef<HTMLElement>(null);
  const firstInputRef = useRef<HTMLInputElement>(null);
  const isCreatingRef = useRef(isCreating);
  const [kind, setKind] = useState<ChatKind>("oneOnOne");
  const [recipientsText, setRecipientsText] = useState("");
  const [guestRecipientsText, setGuestRecipientsText] = useState("");
  const [directoryQuery, setDirectoryQuery] = useState("");
  const [directoryPeople, setDirectoryPeople] = useState<DirectoryPerson[]>([]);
  const [directoryIssue, setDirectoryIssue] = useState("");
  const [isSearchingPeople, setIsSearchingPeople] = useState(false);
  const [didSearchPeople, setDidSearchPeople] = useState(false);
  const [topic, setTopic] = useState("");
  const [validationIssue, setValidationIssue] = useState("");
  const searchSequence = useRef(0);

  useEffect(() => { isCreatingRef.current = isCreating; }, [isCreating]);

  useEffect(() => {
    const query = directoryQuery.trim();
    if (query.length < 2) {
      searchSequence.current += 1;
      setDirectoryPeople([]);
      setDirectoryIssue("");
      setIsSearchingPeople(false);
      setDidSearchPeople(false);
      return;
    }

    const sequence = ++searchSequence.current;
    setDirectoryPeople([]);
    setDirectoryIssue("");
    setIsSearchingPeople(false);
    setDidSearchPeople(false);
    const timeout = window.setTimeout(() => {
      setIsSearchingPeople(true);
      void searchPeople(query)
        .then((people) => {
          if (sequence !== searchSequence.current) return;
          setDirectoryPeople(people);
          setDidSearchPeople(true);
        })
        .catch((error: unknown) => {
          if (sequence !== searchSequence.current) return;
          const searchIssue = readAppError(error, "Não foi possível pesquisar no diretório.");
          setDirectoryIssue(searchIssue.code === "graph_forbidden"
            ? "Sua conta ou tenant não autorizou a busca no diretório. Você ainda pode informar o UPN manualmente."
            : `${searchIssue.message} Você ainda pode informar o UPN manualmente.`);
        })
        .finally(() => {
          if (sequence === searchSequence.current) setIsSearchingPeople(false);
        });
    }, 350);

    return () => {
      window.clearTimeout(timeout);
      if (sequence === searchSequence.current) searchSequence.current += 1;
    };
  }, [directoryQuery, searchPeople]);

  useEffect(() => {
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    firstInputRef.current?.focus();
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isCreatingRef.current) onClose();
      if (event.key !== "Tab") return;
      const focusable = dialogRef.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), textarea:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
      );
      if (!focusable?.length) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      previousFocus?.focus();
    };
  }, [onClose]);

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const recipients = recipientsText.split(/[,;\n]+/).map((recipient) => recipient.trim()).filter(Boolean);
    const guestRecipients = guestRecipientsText.split(/[,;\n]+/).map((recipient) => recipient.trim()).filter(Boolean);
    const allRecipients = [...recipients, ...guestRecipients];
    if (allRecipients.length === 0) {
      setValidationIssue("Adicione ao menos um participante para iniciar a conversa.");
      return;
    }
    if (kind === "oneOnOne" && allRecipients.length !== 1) {
      setValidationIssue("Informe apenas um UPN para uma conversa individual.");
      return;
    }
    if (kind === "group" && allRecipients.length < 2) {
      setValidationIssue("Adicione pelo menos duas pessoas para criar um grupo.");
      return;
    }
    const uniqueRecipients = new Set(allRecipients.map((recipient) => recipient.toLocaleLowerCase()));
    if (uniqueRecipients.size !== allRecipients.length) {
      setValidationIssue("Remova os endereços repetidos da lista.");
      return;
    }
    if (kind === "group" && !topic.trim()) {
      setValidationIssue("Dê um nome para a conversa em grupo.");
      return;
    }
    setValidationIssue("");
    onCreate(recipients, guestRecipients, kind === "group" ? topic.trim() : null);
  };

  const addPerson = (person: DirectoryPerson) => {
    const address = person.userPrincipalName || person.mail;
    if (!address) return;
    setRecipientsText((current) => {
      if (kind === "oneOnOne") return address;
      const recipients = current
        .split(/[,;\n]+/)
        .map((recipient) => recipient.trim())
        .filter(Boolean);
      if (recipients.some((recipient) => recipient.toLocaleLowerCase() === address.toLocaleLowerCase())) {
        return recipients.join(", ");
      }
      return [...recipients, address].join(", ");
    });
    setValidationIssue("");
    setDirectoryQuery("");
  };

  return (
    <div
      className="fixed inset-0 z-[80] grid place-items-center bg-chat-members-backdrop-background p-5"
      onMouseDown={(event) => {
        if (!isCreating && event.target === event.currentTarget) onClose();
      }}
    >
      <section
        ref={dialogRef}
        className="flex max-h-[min(560px,calc(100vh-40px))] w-[min(460px,calc(100vw-40px))] flex-col overflow-hidden rounded-[14px] border border-line bg-surface-1 shadow-[0_18px_60px_var(--chat-members-dialog-box-shadow)]"
        role="dialog"
        aria-modal="true"
        aria-labelledby="new-chat-title"
      >
        <header className={chatUiStyles.dialogs.header}>
          <div className={chatUiStyles.dialogs.icon}><MessageSquarePlus /></div>
          <div>
            <h2 id="new-chat-title" className={chatUiStyles.dialogs.title}>Nova conversa</h2>
          </div>
          <button type="button" className="relative inline-flex h-8 min-w-8 items-center justify-center gap-1.5 rounded-[7px] border-0 bg-transparent px-[7px] text-muted transition-colors hover:bg-surface-2 hover:text-app-text" aria-label="Fechar nova conversa" onClick={onClose} disabled={isCreating}>
            <X size={17} />
          </button>
        </header>
        <form className={chatUiStyles.dialogs.form} onSubmit={submit}>
          <fieldset className="grid gap-1.5 border-0 p-0">
            <legend className="mb-1.5 text-xs font-semibold text-app-text">Tipo de conversa</legend>
            <div className="flex gap-2">
              <button type="button" className={`inline-flex min-h-9 cursor-pointer items-center gap-1.5 rounded-md border px-3 text-xs transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright ${kind === "oneOnOne" ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-1 text-app-text"}`} aria-pressed={kind === "oneOnOne"} onClick={() => { setKind("oneOnOne"); setValidationIssue(""); }}>
                <MessageSquarePlus size={15} /> Individual
              </button>
              <button type="button" className={`inline-flex min-h-9 cursor-pointer items-center gap-1.5 rounded-md border px-3 text-xs transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-brand-bright ${kind === "group" ? "border-brand bg-brand-wash text-brand-bright" : "border-line bg-surface-1 text-app-text"}`} aria-pressed={kind === "group"} onClick={() => { setKind("group"); setValidationIssue(""); }}>
                <Users size={15} /> Grupo
              </button>
            </div>
          </fieldset>
          <div className="grid gap-1.5">
            <label htmlFor="new-chat-directory-search" className="text-xs font-semibold text-app-text">Buscar pessoa no diretório</label>
            <input
              id="new-chat-directory-search"
              ref={firstInputRef}
              type="search"
              value={directoryQuery}
              onChange={(event) => setDirectoryQuery(event.target.value)}
              placeholder="Digite pelo menos 2 caracteres do nome"
              disabled={isCreating}
              autoComplete="off"
              className={chatUiStyles.dialogs.input}
              aria-describedby="new-chat-directory-hint"
              aria-controls="new-chat-directory-results"
            />
            <small id="new-chat-directory-hint" className={chatUiStyles.dialogs.hint}>A busca usa o diretório Microsoft; se a permissão não estiver disponível, informe o UPN abaixo.</small>
            {directoryIssue && <p role="status" className="text-xs text-warning">{directoryIssue}</p>}
            {isSearchingPeople && <p role="status" className="inline-flex items-center gap-1.5 text-xs text-muted"><LoaderCircle className="animate-spin" size={13} /> Pesquisando pessoas…</p>}
            {didSearchPeople && directoryPeople.length === 0 && !directoryIssue && <p role="status" className="text-xs text-muted">Nenhuma pessoa encontrada.</p>}
            {directoryPeople.length > 0 && (
              <ul id="new-chat-directory-results" className="max-h-44 overflow-y-auto rounded-md border border-line bg-surface-1" aria-label="Pessoas encontradas">
                {directoryPeople.map((person) => {
                  const address = person.userPrincipalName || person.mail;
                  return (
                    <UserProfileHoverTarget key={person.id} person={person}>{(hoverProps) => <li className="border-b border-line last:border-b-0">
                      <button
                        {...hoverProps}
                        type="button"
                        className="flex min-h-12 w-full cursor-pointer flex-col justify-center px-3 py-1.5 text-left transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright disabled:cursor-not-allowed disabled:opacity-50"
                        onClick={() => addPerson(person)}
                        disabled={isCreating || !address}
                      >
                        <span className="max-w-full truncate text-sm font-semibold text-app-text">{person.displayName || address || "Pessoa"}</span>
                        {address && <span className="max-w-full truncate text-xs text-muted">{address}</span>}
                      </button>
                    </li>}</UserProfileHoverTarget>
                  );
                })}
              </ul>
            )}
          </div>
          <label className={chatUiStyles.dialogs.field}>
            <span>{kind === "oneOnOne" ? "UPN de membro ou convidado externo" : "UPNs de membros ou convidados externos"}</span>
            <textarea
              value={recipientsText}
              onChange={(event) => { setRecipientsText(event.target.value); setValidationIssue(""); }}
              placeholder={kind === "oneOnOne" ? "nome@empresa.com" : "Uma pessoa por linha ou separadas por vírgula"}
              rows={kind === "oneOnOne" ? 1 : 3}
              disabled={isCreating}
              autoComplete="off"
              spellCheck={false}
              aria-describedby="new-chat-recipient-hint"
              className={chatUiStyles.dialogs.textarea}
            />
            <small id="new-chat-recipient-hint" className={chatUiStyles.dialogs.hint}>Informe membros do tenant ou usuários externos. Para grupos, separe cada participante por vírgula ou linha.</small>
          </label>
          <label className={chatUiStyles.dialogs.field}>
            <span>{kind === "oneOnOne" ? "UPN de convidado interno (opcional)" : "UPNs de convidados internos (opcional)"}</span>
            <textarea
              value={guestRecipientsText}
              onChange={(event) => { setGuestRecipientsText(event.target.value); setValidationIssue(""); }}
              placeholder={kind === "oneOnOne" ? "convidado@empresa.com" : "Convidados internos, separados por vírgula ou linha"}
              rows={kind === "oneOnOne" ? 1 : 2}
              disabled={isCreating}
              autoComplete="off"
              spellCheck={false}
              aria-describedby="new-chat-guest-recipient-hint"
              className={chatUiStyles.dialogs.textarea}
            />
            <small id="new-chat-guest-recipient-hint" className={chatUiStyles.dialogs.hint}>Use este campo somente para contas existentes no seu tenant cujo tipo no Entra seja Guest. O Graph exige o papel guest para elas.</small>
          </label>
          {kind === "group" && (
            <label className={chatUiStyles.dialogs.field}>
              <span>Nome do grupo</span>
              <input className={chatUiStyles.dialogs.input} value={topic} onChange={(event) => { setTopic(event.target.value); setValidationIssue(""); }} maxLength={250} disabled={isCreating} placeholder="Ex.: Projeto Atlas" />
            </label>
          )}
          {(validationIssue || issue) && <div className={chatUiStyles.dialogs.error} role="alert">{validationIssue || issue?.message}</div>}
          <footer className={chatUiStyles.dialogs.actions}>
            <button type="button" className={chatUiStyles.dialogs.cancel} onClick={onClose} disabled={isCreating}>Cancelar</button>
            <button type="submit" className="inline-flex min-h-[34px] items-center justify-center gap-2 whitespace-nowrap rounded-[7px] border border-brand bg-brand px-3 font-semibold text-text-on-accent transition-colors hover:border-brand-hover hover:bg-brand-hover active:bg-brand-pressed" disabled={isCreating}>
              {isCreating ? <LoaderCircle className="animate-spin" size={15} /> : <MessageSquarePlus size={15} />}
              {isCreating ? "Criando…" : "Iniciar conversa"}
            </button>
          </footer>
        </form>
      </section>
    </div>
  );
}
