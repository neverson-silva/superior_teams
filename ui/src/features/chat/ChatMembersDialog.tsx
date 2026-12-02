import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState } from "react";
import {
  DismissRegular,
  ErrorCircleRegular,
  PeopleRegular,
  PersonAddRegular,
  PersonSubtractRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";
import { readAppError } from "../../lib/app-error";
import type { AuthIssue } from "../../stores/auth.store";
import type { DirectoryPerson } from "./chat-types";
import { UserProfileHoverTarget } from "./UserProfileHoverCard";

export type ChatMember = {
  id: string | null;
  userId: string | null;
  displayName: string | null;
  roles: string[];
};

export function ChatMembersDialog({
  chatTitle,
  members,
  isLoading,
  issue,
  canManageMembers,
  currentUserId,
  removingUserId,
  addingUserId,
  actionIssue,
  searchPeople,
  onClose,
  onRetry,
  onRemove,
  onAdd,
}: {
  chatTitle: string;
  members: ChatMember[];
  isLoading: boolean;
  issue: AuthIssue | null;
  canManageMembers: boolean;
  currentUserId: string;
  removingUserId: string | null;
  addingUserId: string | null;
  actionIssue: string | null;
  searchPeople: (query: string) => Promise<DirectoryPerson[]>;
  onClose: () => void;
  onRetry: () => void;
  onRemove: (userId: string) => void;
  onAdd: (person: DirectoryPerson, shareHistory: boolean, addAsGuest: boolean) => Promise<boolean>;
}) {
  const { t } = useLocale();

  const dialogRef = useRef<HTMLElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const [confirmRemoveId, setConfirmRemoveId] = useState<string | null>(null);
  const [directoryQuery, setDirectoryQuery] = useState("");
  const [shareHistory, setShareHistory] = useState(false);
  const [addAsGuest, setAddAsGuest] = useState(false);
  const [directoryPeople, setDirectoryPeople] = useState<DirectoryPerson[]>([]);
  const [directoryIssue, setDirectoryIssue] = useState("");
  const [isSearchingPeople, setIsSearchingPeople] = useState(false);
  const [didSearchPeople, setDidSearchPeople] = useState(false);
  const searchSequence = useRef(0);

  useEffect(() => {
    const query = directoryQuery.trim();
    if (!canManageMembers || query.length < 2) {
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
      void searchPeople(query).then((people) => {
        if (sequence !== searchSequence.current) return;
        setDirectoryPeople(people);
        setDidSearchPeople(true);
      }).catch((error: unknown) => {
        if (sequence !== searchSequence.current) return;
        const searchIssue = readAppError(error, t("chat-members.directoryFailed"));
        setDirectoryIssue(searchIssue.code === "graph_forbidden"
          ? t("chat-members.directoryForbidden")
          : searchIssue.message);
      }).finally(() => {
        if (sequence === searchSequence.current) setIsSearchingPeople(false);
      });
    }, 300);
    return () => {
      window.clearTimeout(timeout);
      if (sequence === searchSequence.current) searchSequence.current += 1;
    };
  }, [canManageMembers, directoryQuery, searchPeople]);

  const addPerson = async (person: DirectoryPerson) => {
    if (await onAdd(person, shareHistory, addAsGuest)) {
      setDirectoryQuery("");
      setDirectoryPeople([]);
      setDidSearchPeople(false);
      setAddAsGuest(false);
    }
  };

  useEffect(() => {
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeButtonRef.current?.focus();
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
      if (event.key !== "Tab") return;
      const focusable = dialogRef.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), [tabindex]:not([tabindex="-1"])',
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

  return (
    <div className="fixed inset-0 z-[80] grid place-items-center bg-chat-members-backdrop-background p-5" onMouseDown={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section ref={dialogRef} className="flex max-h-[min(560px,calc(100vh-40px))] w-[min(420px,100%)] flex-col overflow-hidden rounded-[14px] border border-line bg-surface-1 shadow-[0_18px_60px_var(--chat-members-dialog-box-shadow)]" role="dialog" aria-modal="true" aria-labelledby="chat-members-title">
        <header className="flex min-h-[62px] shrink-0 items-center gap-3 border-b border-line px-4 py-3">
          <div className="grid size-9 shrink-0 place-items-center rounded-full bg-brand/10 text-brand-bright"><PeopleRegular fontSize={17} /></div>
          <div className="min-w-0 flex-1">
            <h2 id="chat-members-title" className="m-0 text-sm font-semibold">{t("chat-members.participants")}</h2>
            <p className="m-0 mt-0.5 truncate text-[11px] text-muted" title={chatTitle}>{chatTitle}</p>
          </div>
          <button ref={closeButtonRef} type="button" className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright" aria-label={t("chat-members.close")} onClick={onClose}>
            <DismissRegular fontSize={17} />
          </button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto p-3" aria-live="polite">
          {isLoading ? (
            <div className="flex min-h-24 items-center justify-center gap-2 text-xs text-muted"><SpinnerIosRegular className="animate-spin" fontSize={19} /><span>{t("chat-members.loading")}</span></div>
          ) : issue ? (
            <div className="flex min-h-24 flex-col items-center justify-center gap-2 text-center text-xs text-danger" role="alert">
              <ErrorCircleRegular fontSize={17} />
              <span>{issue.message}</span>
              <button type="button" className="min-h-8 rounded-md border border-line bg-surface-2 px-3 text-xs font-medium text-app-text hover:bg-surface-3" onClick={onRetry}>{t("chat-members.retry")}</button>
            </div>
          ) : members.length === 0 && !canManageMembers ? (
            <div className="flex min-h-24 items-center justify-center text-xs text-muted">{t("chat-members.none")}</div>
          ) : (
            <>
              {canManageMembers && <section className="mb-4 rounded-md border border-line bg-surface-2 p-3" aria-label={t("chat-members.addParticipant")}>
                <label htmlFor="chat-member-directory-search" className="mb-1.5 block text-xs font-semibold text-app-text">{t("chat-members.addPerson")}</label>
                <input
                  id="chat-member-directory-search"
                  type="search"
                  value={directoryQuery}
                  onChange={(event) => setDirectoryQuery(event.target.value)}
                  placeholder={t("chat-members.searchPlaceholder")}
                  autoComplete="off"
                  className="min-h-9 w-full rounded-md border border-line bg-surface-1 px-3 text-xs text-app-text outline-none placeholder:text-muted focus-visible:outline-2 focus-visible:outline-brand-bright"
                />
                <label className="mt-2 flex cursor-pointer items-start gap-2 text-[10px] text-app-text">
                  <input
                    type="checkbox"
                    checked={shareHistory}
                    onChange={(event) => setShareHistory(event.target.checked)}
                    className="mt-0.5 size-3.5 accent-brand"
                  />
                  <span>{t("chat-members.shareHistory")}</span>
                </label>
                <p className="m-0 mt-1 text-[10px] text-muted">
                  {shareHistory
                    ? t("chat-members.historyShared")
                    : t("chat-members.historyNotShared")}
                </p>
                <label className="mt-2 flex cursor-pointer items-start gap-2 text-[10px] text-app-text">
                  <input type="checkbox" checked={addAsGuest} onChange={(event) => setAddAsGuest(event.target.checked)} className="mt-0.5 size-3.5 accent-brand" />
                  <span>{t("chat-members.guestCheckbox")}</span>
                </label>
                <p className="m-0 mt-1 text-[10px] text-muted">{t("chat-members.guestHelp")}</p>
                <div className="mt-1.5" aria-live="polite">
                  {directoryQuery.trim().length > 0 && directoryQuery.trim().length < 2 && <p className="m-0 text-[10px] text-muted">{t("chat-members.minChars")}</p>}
                  {isSearchingPeople && <p className="m-0 inline-flex items-center gap-1.5 text-[10px] text-muted"><SpinnerIosRegular fontSize={12} className="animate-spin" />{t("chat-members.searching")}</p>}
                  {directoryIssue && <p className="m-0 text-[10px] text-warning" role="status">{directoryIssue}</p>}
                  {didSearchPeople && directoryPeople.length === 0 && !directoryIssue && <p className="m-0 text-[10px] text-muted">{t("chat-members.noPeople")}</p>}
                </div>
                {directoryPeople.length > 0 && <ul className="mt-2 max-h-40 overflow-y-auto rounded-md border border-line bg-surface-1 p-1">
                  {directoryPeople.map((person) => {
                    const address = person.userPrincipalName || person.mail;
                    const isCurrentUser = sameIdentity(person.id, currentUserId);
                    const alreadyMember = isCurrentUser || members.some((member) => member.userId && sameIdentity(member.userId, person.id));
                    return <li key={person.id} className="flex min-h-10 items-center gap-2 rounded px-2 py-1 hover:bg-surface-2">
                      <UserProfileHoverTarget person={{ id: person.id, displayName: person.displayName }}>{(hoverProps) => <span {...hoverProps} className="min-w-0 flex-1 cursor-pointer">
                        <span className="block truncate text-[11px] font-medium text-app-text">{person.displayName || address || t("chat-members.person")}</span>
                        {address && <span className="block truncate text-[10px] text-muted">{address}</span>}
                      </span>}</UserProfileHoverTarget>
                      <button type="button" className="inline-flex min-h-7 shrink-0 items-center gap-1 rounded-md border border-line bg-surface-2 px-2 text-[10px] font-medium text-app-text hover:border-brand hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-50" disabled={!address || alreadyMember || Boolean(addingUserId) || Boolean(removingUserId)} onClick={() => void addPerson(person)}>
                        {addingUserId === person.id ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : alreadyMember ? null : <PersonAddRegular fontSize={12} />}
                        {isCurrentUser ? t("chat-members.youAlready") : alreadyMember ? t("chat-members.already") : addingUserId === person.id ? t("chat-members.adding") : addAsGuest ? t("chat-members.addGuest") : t("chat-members.add")}
                      </button>
                    </li>;
                  })}
                </ul>}
              </section>}
              {members.length === 0 && <div className="flex min-h-16 items-center justify-center text-xs text-muted">{t("chat-members.none")}</div>}
              <div className="mb-2 px-1 text-[10px] text-muted">{members.length} {members.length === 1 ? t("chat-members.participant") : t("chat-members.participantsCount")}</div>
              <ul className="m-0 flex list-none flex-col gap-1 p-0">
                {members.map((member, index) => {
                  const name = member.displayName?.trim() || t("chat-members.teamsParticipant");
                  const role = member.roles.includes("owner") ? t("chat-members.owner") : member.roles.includes("guest") ? t("chat-members.guest") : "";
                  const isCurrentUser = member.userId ? sameIdentity(member.userId, currentUserId) : false;
                  const canRemove = canManageMembers && member.userId && !isCurrentUser;
                  return (
                    <UserProfileHoverTarget key={member.id ?? member.userId ?? `${name}-${index}`} person={{ id: member.userId, displayName: name }}>{(hoverProps) => <li {...hoverProps} className="flex min-h-11 cursor-pointer items-center gap-2 rounded-md px-2 hover:bg-surface-2">
                      <span className="grid size-8 shrink-0 place-items-center rounded-full bg-avatar-blue text-[10px] font-semibold text-text-on-accent" aria-hidden="true">{initialsFor(name)}</span>
                      <span className={`min-w-0 flex-1 truncate text-xs font-medium text-app-text ${member.userId ? "cursor-pointer" : ""}`}>{name}</span>
                      {role && <span className="shrink-0 rounded-full bg-surface-3 px-2 py-0.5 text-[9px] text-muted">{role}</span>}
                      {canRemove && (confirmRemoveId === member.userId ? <span className="ml-auto inline-flex shrink-0 items-center gap-1">
                        <span className="sr-only">{t("chat-members.confirmRemove", { name: name })}</span>
                        <button type="button" className="inline-flex min-h-7 items-center rounded-md bg-danger/10 px-2 text-[10px] font-medium text-danger hover:bg-danger/20 disabled:opacity-50" disabled={Boolean(removingUserId) || Boolean(addingUserId)} onClick={() => onRemove(member.userId!)}>
                          {removingUserId === member.userId ? <SpinnerIosRegular fontSize={12} className="animate-spin" /> : t("chat-members.confirm")}
                        </button>
                        <button type="button" className="inline-flex min-h-7 items-center rounded-md px-2 text-[10px] text-muted hover:bg-surface-2 disabled:opacity-50" disabled={Boolean(removingUserId) || Boolean(addingUserId)} onClick={() => setConfirmRemoveId(null)}>{t("chat-members.cancel")}</button>
                      </span> : <button type="button" className="ml-auto inline-flex size-7 shrink-0 items-center justify-center rounded-md text-muted hover:bg-danger/10 hover:text-danger focus-visible:outline-2 focus-visible:outline-brand-bright disabled:opacity-50" aria-label={t("chat-members.removeFromGroup", { name: name })} title={t("chat-members.removeTitle")} disabled={Boolean(removingUserId) || Boolean(addingUserId)} onClick={() => setConfirmRemoveId(member.userId!)}><PersonSubtractRegular fontSize={14} /></button>)}
                    </li>}</UserProfileHoverTarget>
                  );
                })}
              </ul>
              {actionIssue && <div className="mt-3 flex items-start gap-2 rounded-md border border-danger/30 bg-danger/10 p-2 text-[11px] text-danger" role="alert"><ErrorCircleRegular fontSize={15} className="mt-0.5 shrink-0" /><span>{actionIssue}</span></div>}
            </>
          )}
        </div>
      </section>
    </div>
  );
}

function sameIdentity(left: string, right: string) {
  const normalize = (value: string) => value.trim().replace(/^8:orgid:/i, "").toLocaleLowerCase();
  return Boolean(normalize(left)) && normalize(left) === normalize(right);
}

function initialsFor(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length < 2) return (words[0] ?? "T").slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[words.length - 1][0]}`.toUpperCase();
}
