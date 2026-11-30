import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useMeetingDismissableLayer } from "./useMeetingDismissableLayer";
import {
  ArrowLeftRegular,
  CheckmarkRegular,
  DismissRegular,
  LinkRegular,
  MailRegular,
  PeopleTeamRegular,
  PersonAddRegular,
  SearchRegular,
  SpinnerIosRegular,
} from "@fluentui/react-icons";


type DirectoryPerson = {
  id: string;
  displayName: string | null;
  mail: string | null;
  userPrincipalName: string | null;
};

type InviteOutcome = { success: boolean; nonce: number };

export function MeetingInviteDialog({
  title,
  joinUrl,
  inviteOutcome,
  triggerRef,
  onClose,
}: {
  title: string;
  joinUrl: string;
  inviteOutcome?: InviteOutcome;
  triggerRef?: RefObject<HTMLElement | null>;
  onClose: () => void;
}) {
  const { t } = useLocale();

  const [view, setView] = useState<"actions" | "people">("actions");
  const [query, setQuery] = useState("");
  const [people, setPeople] = useState<DirectoryPerson[]>([]);
  const [selected, setSelected] = useState<DirectoryPerson[]>([]);
  const [searching, setSearching] = useState(false);
  const [didSearch, setDidSearch] = useState(false);
  const [searchFailed, setSearchFailed] = useState(false);
  const [inviteStatus, setInviteStatus] = useState<"idle" | "pending" | "success" | "failed">("idle");
  const [feedback, setFeedback] = useState<"copied" | "copyFailed" | "emailFailed" | null>(null);
  const [copying, setCopying] = useState(false);
  const sequence = useRef(0);
  const searchInput = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLElement | null>(null);
  const fallbackTriggerRef = useRef<HTMLElement | null>(null);
  const returnFocusRef = triggerRef ?? fallbackTriggerRef;

  useMeetingDismissableLayer({
    open: true,
    contentRef,
    triggerRef: returnFocusRef,
    onDismiss: () => onClose(),
    modal: true,
    autoFocus: true,
  });

  useEffect(() => {
    if (view !== "people") return;
    searchInput.current?.focus();
  }, [view]);

  useEffect(() => {
    if (!inviteOutcome) return;
    setInviteStatus(inviteOutcome.success ? "success" : "failed");
    if (inviteOutcome.success) setSelected([]);
  }, [inviteOutcome]);

  useEffect(() => {
    const normalized = query.trim();
    const request = ++sequence.current;
    if (view !== "people" || normalized.length < 2) {
      setPeople([]);
      setSearching(false);
      setDidSearch(false);
      setSearchFailed(false);
      return;
    }

    const timeout = window.setTimeout(() => {
      setSearching(true);
      setSearchFailed(false);
      void invoke<DirectoryPerson[]>("search_directory_people", { query: normalized })
        .then((items) => {
          if (request !== sequence.current) return;
          setPeople(items);
          setDidSearch(true);
        })
        .catch(() => {
          if (request !== sequence.current) return;
          setPeople([]);
          setDidSearch(true);
          setSearchFailed(true);
        })
        .finally(() => {
          if (request === sequence.current) setSearching(false);
        });
    }, 250);
    return () => window.clearTimeout(timeout);
  }, [query, view]);

  async function copyLink() {
    setFeedback(null);
    setCopying(true);
    try {
      await navigator.clipboard.writeText(joinUrl);
      setFeedback("copied");
    } catch {
      setFeedback("copyFailed");
    } finally {
      setCopying(false);
    }
  }

  async function shareByEmail() {
    setFeedback(null);
    try {
      await invoke("open_meeting_invite_email", {
        joinUrl,
        meetingTitle: title,
        subject: t("meeting.inviteEmailSubject", { arg1: title }),
        body: t("meeting.inviteEmailBody", { arg1: title, arg2: joinUrl }),
      });
    } catch {
      setFeedback("emailFailed");
    }
  }

  function togglePerson(person: DirectoryPerson) {
    setInviteStatus("idle");
    setSelected((current) => current.some((item) => item.id === person.id)
      ? current.filter((item) => item.id !== person.id)
      : [...current, person]);
  }

  async function addPeople() {
    if (!selected.length) return;
    setInviteStatus("pending");
    try {
      await invoke("invite_meeting_participants", { people: selected });
    } catch {
      setInviteStatus("failed");
    }
  }

  const feedbackText = feedback === "copied" ? t("meeting.inviteCopied")
    : feedback === "copyFailed" ? t("meeting.inviteCopyFailed")
      : feedback === "emailFailed" ? t("meeting.inviteEmailFailed") : "";

  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-4 motion-safe:animate-[meeting-enter_180ms_ease-out_both]"
    >
      <section ref={contentRef} role="dialog" aria-modal="true" aria-labelledby="meeting-invite-title" tabIndex={-1} className="w-[min(420px,calc(100vw-32px))] overflow-hidden rounded-lg border border-line bg-[#292929] text-app-text shadow-2xl">
        <header className="flex items-start gap-4 px-5 pb-4 pt-5">
          {view === "people" && <button type="button" aria-label={t("meeting.invitePeopleBack")} onClick={() => setView("actions")} className="mt-0.5 grid size-8 shrink-0 cursor-pointer place-items-center rounded-lg text-muted hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"><ArrowLeftRegular fontSize={18} /></button>}
          <div className="min-w-0 flex-1">
            <h2 id="meeting-invite-title" className="m-0 text-lg font-semibold leading-6">{view === "actions" ? t("meeting.invitePeopleTitle") : t("meeting.invitePeopleSearchTitle")}</h2>
            {view === "actions" && <p className="mb-0 mt-1.5 text-sm leading-5 text-muted">{t("meeting.invitePeopleDescription")}</p>}
          </div>
          <button type="button" aria-label={t("meeting.inviteClose")} onClick={() => { onClose(); requestAnimationFrame(() => returnFocusRef.current?.focus({ preventScroll: true })); }} className="grid size-8 shrink-0 cursor-pointer place-items-center rounded-lg text-muted transition-colors hover:bg-surface-3 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright"><DismissRegular fontSize={19} /></button>
        </header>

        {view === "actions" ? (
          <div className="space-y-2 px-5 pb-5">
            <InviteAction initialFocus icon={copying ? <SpinnerIosRegular fontSize={19} className="animate-spin" /> : feedback === "copied" ? <CheckmarkRegular fontSize={19} /> : <LinkRegular fontSize={19} />} label={t("meeting.inviteCopyLink")} onClick={() => void copyLink()} />
            <InviteAction icon={<PersonAddRegular fontSize={19} />} label={t("meeting.inviteAddParticipants")} onClick={() => setView("people")} />
            <InviteAction icon={<MailRegular fontSize={19} />} label={t("meeting.inviteShareEmail")} onClick={() => void shareByEmail()} />
            {feedbackText && <p role={feedback === "emailFailed" || feedback === "copyFailed" ? "alert" : "status"} className={`m-0 pt-1 text-sm ${feedback === "emailFailed" || feedback === "copyFailed" ? "text-danger" : "text-emerald-400"}`}>{feedbackText}</p>}
          </div>
        ) : (
          <div className="px-6 pb-6">
            <label className="flex h-11 items-center gap-2.5 rounded-lg border border-line bg-surface-0 px-3 focus-within:border-brand-bright">
              <SearchRegular fontSize={17} className="shrink-0 text-muted" />
              <input ref={searchInput} value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t("meeting.invitePeopleSearchPlaceholder")} className="min-w-0 flex-1 bg-transparent text-sm text-app-text outline-none placeholder:text-muted" />
            </label>
            <p className="mb-2 mt-2 text-xs text-muted">{query.trim().length < 2 ? t("meeting.invitePeopleSearchHint") : searching ? t("meeting.invitePeopleSearching") : searchFailed ? t("meeting.invitePeopleSearchFailed") : ""}</p>
            <div className="max-h-52 overflow-auto rounded-lg">
              {people.map((person) => {
                const name = person.displayName?.trim() || person.mail || person.userPrincipalName || "";
                const address = person.mail || person.userPrincipalName || "";
                const isSelected = selected.some((item) => item.id === person.id);
                return <button key={person.id} type="button" aria-pressed={isSelected} onClick={() => togglePerson(person)} className="flex w-full cursor-pointer items-center gap-3 rounded-lg px-3 py-2.5 text-left transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright">
                  <span className={`grid size-9 shrink-0 place-items-center rounded-full ${isSelected ? "bg-brand text-white" : "bg-surface-3 text-muted"}`}>{isSelected ? <CheckmarkRegular fontSize={17} /> : <PeopleTeamRegular fontSize={17} />}</span>
                  <span className="min-w-0 flex-1"><span className="block truncate text-sm font-medium">{name}</span>{address && <span className="block truncate text-xs text-muted">{address}</span>}</span>
                  {isSelected && <CheckmarkRegular fontSize={17} className="shrink-0 text-brand-bright" />}
                </button>;
              })}
              {!searching && didSearch && !searchFailed && people.length === 0 && <p className="m-0 px-3 py-4 text-sm text-muted">{t("meeting.invitePeopleEmpty")}</p>}
            </div>
            {selected.length > 0 && <p className="mb-0 mt-3 text-xs text-muted">{t("meeting.invitePeopleSelected")}: {selected.map((person) => person.displayName?.trim() || person.mail || person.userPrincipalName).join(", ")}</p>}
            {inviteStatus !== "idle" && <p role={inviteStatus === "failed" ? "alert" : "status"} className={`mb-0 mt-3 text-sm ${inviteStatus === "failed" ? "text-danger" : inviteStatus === "success" ? "text-emerald-400" : "text-muted"}`}>
              {inviteStatus === "pending" ? t("meeting.invitePeopleAdding") : inviteStatus === "success" ? t("meeting.invitePeopleSent") : t("meeting.invitePeopleFailed")}
            </p>}
            <div className="mt-5 flex justify-end">
              <button type="button" disabled={!selected.length || inviteStatus === "pending"} onClick={() => void addPeople()} className="inline-flex h-10 cursor-pointer items-center gap-2 rounded-lg bg-brand px-4 text-sm font-semibold text-white transition-colors hover:bg-brand-hover disabled:cursor-not-allowed disabled:opacity-50">
                {inviteStatus === "pending" && <SpinnerIosRegular fontSize={16} className="animate-spin" />}{t("meeting.invitePeopleAddSelected")}
              </button>
            </div>
          </div>
        )}
      </section>
    </div>
  );
}

function InviteAction({ icon, label, onClick, initialFocus = false }: { icon: ReactNode; label: string; onClick: () => void; initialFocus?: boolean }) {
  return <button type="button" data-meeting-initial-focus={initialFocus ? "true" : undefined} onClick={onClick} className="flex min-h-12 w-full cursor-pointer items-center gap-4 rounded-md border border-[#555] bg-transparent px-4 text-left text-sm font-semibold transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white">
    <span className="shrink-0 text-app-text">{icon}</span><span>{label}</span>
  </button>;
}
