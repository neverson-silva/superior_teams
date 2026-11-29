import { useLocale } from "../../i18n/LocaleProvider";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { BriefcaseBusiness, Clock3, LoaderCircle, Mail, MessageCircle, Network, Phone, RefreshCw, Video, X } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { PresenceIndicator } from "../../components/Avatar";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { readCachedProfilePhoto } from "../../lib/profile-photos";
import { readAppError } from "../../lib/app-error";
import { presenceKey, usePresenceStore } from "../../stores/presence.store";
import { describePresence, toAvatarPresence } from "./presence-display";
import { loadChatUserProfile, readCachedChatUserProfile, type ChatUserProfile } from "./user-profile-cache";

type ProfileTab = "overview" | "profile";
type ProfileLoadState = "loading" | "success" | "error";
type PresenceSnapshot = {
  presence: { userId: string; availability: string; activity: string | null; outOfOffice: boolean; observedAt: number }[];
};
type OrgChartPerson = { id: string; displayName: string | null; jobTitle: string | null };
type OrgChart = { manager: OrgChartPerson | null; directReports: OrgChartPerson[] };
type ProfileAction = "chat" | "audio" | "video" | null;

export function UserProfileDialog({ userId, mentionName, onClose, onOpenChat, onStartCall }: {
  userId: string;
  mentionName: string;
  onClose: () => void;
  onOpenChat: (userId: string) => Promise<void>;
  onStartCall: (userId: string, withVideo: boolean) => Promise<void>;
}) {
  const { t, locale } = useLocale();

  const dialogRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const requestId = useRef(0);
  const cachedAtMount = readCachedChatUserProfile(userId);
  const [profileState, setProfileState] = useState<{ userId: string; profile: ChatUserProfile | null; state: ProfileLoadState; issue: string }>(() => ({
    userId,
    profile: cachedAtMount,
    state: cachedAtMount ? "success" : "loading",
    issue: "",
  }));
  const cachedPhotoAtMount = readCachedProfilePhoto(userId);
  const [photoState, setPhotoState] = useState<"loading" | "ready" | "empty">(() => cachedPhotoAtMount === undefined ? "loading" : cachedPhotoAtMount ? "ready" : "empty");
  const [presenceLoading, setPresenceLoading] = useState(() => {
    const cached = usePresenceStore.getState().byUserId[presenceKey(userId)];
    return !cached || Date.now() - cached.observedAt >= 5 * 60_000;
  });
  const [presenceIssue, setPresenceIssue] = useState("");
  const [tab, setTab] = useState<ProfileTab>("overview");
  const [orgOpen, setOrgOpen] = useState(false);
  const [orgState, setOrgState] = useState<{ status: "idle" | "loading" | "success" | "error"; value: OrgChart | null; issue: string }>({ status: "idle", value: null, issue: "" });
  const [actionState, setActionState] = useState<ProfileAction>(null);
  const [actionIssue, setActionIssue] = useState("");
  const presence = usePresenceStore((state) => state.byUserId[presenceKey(userId)]);
  const profile = profileState.userId === userId ? profileState.profile : null;
  const profileStateForUser = profileState.userId === userId ? profileState.state : "loading";
  const profileIssue = profileState.userId === userId ? profileState.issue : "";
  const displayName = profile?.displayName?.trim() || mentionName.trim() || t("profile-hover.unknownUser");
  const department = profile?.department?.trim() || "";
  const title = profile?.jobTitle?.trim() || "";
  const email = profile?.mail?.trim() || profile?.userPrincipalName?.trim() || "";
  const principal = profile?.userPrincipalName?.trim() || "";
  const availability = presence
    ? toAvatarPresence(presence.availability, presence.activity, presence.outOfOffice)
    : null;
  const presenceLabel = presence
    ? describePresence(presence.availability, presence.activity, presence.outOfOffice, locale)
    : "";

  const loadProfile = useCallback(async () => {
    const currentRequest = ++requestId.current;
    const cached = readCachedChatUserProfile(userId);
    setProfileState({ userId, profile: cached, state: cached ? "success" : "loading", issue: "" });
    try {
      const result = await loadChatUserProfile(userId);
      if (currentRequest === requestId.current) setProfileState({ userId, profile: result, state: "success", issue: "" });
    } catch (error) {
      if (currentRequest !== requestId.current) return;
      const result = readAppError(error, t("profile-hover.profileUnavailable"));
      setProfileState({
        userId,
        profile: cached,
        state: cached ? "success" : "error",
        issue: result.message,
      });
    }
  }, [t("profile-hover.profileUnavailable"), userId]);

  useEffect(() => {
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeRef.current?.focus();
    setTab("overview");
    void loadProfile();
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => {
      requestId.current += 1;
      window.removeEventListener("keydown", closeOnEscape);
      previousFocus?.focus();
    };
  }, [loadProfile, onClose, userId]);

  useEffect(() => {
    let active = true;
    const current = usePresenceStore.getState().byUserId[presenceKey(userId)];
    const fresh = current && Date.now() - current.observedAt < 5 * 60_000;
    if (fresh) {
      setPresenceLoading(false);
      setPresenceIssue("");
      return;
    }
    setPresenceLoading(true);
    setPresenceIssue("");
    void invoke<PresenceSnapshot>("watch_chat_presence", { userIds: [userId] }).then((snapshot) => {
      if (active) usePresenceStore.getState().applyUpdates(snapshot.presence);
    }).catch((error: unknown) => {
      if (active && !usePresenceStore.getState().byUserId[presenceKey(userId)]) {
        setPresenceIssue(readAppError(error, t("profile-hover.presenceUnavailable")).message);
      }
    }).finally(() => { if (active) setPresenceLoading(false); });
    return () => { active = false; };
  }, [t("profile-hover.presenceUnavailable"), userId]);

  function handleDialogKeyDown(event: ReactKeyboardEvent<HTMLElement>) {
    if (event.key !== "Tab" || !dialogRef.current) return;
    const focusable = dialogRef.current.querySelectorAll<HTMLElement>(
      'button:not([disabled]), a[href], input:not([disabled]), [tabindex]:not([tabindex="-1"])',
    );
    const first = focusable.item(0);
    const last = focusable.item(focusable.length - 1);
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  const loadingProfile = profileStateForUser === "loading";
  const noContactData = !email && !principal && !department && !title;

  const openOrganization = async () => {
    setOrgOpen(true);
    if (orgState.status === "loading" || orgState.status === "success") return;
    setOrgState({ status: "loading", value: null, issue: "" });
    try {
      const value = await invoke<OrgChart>("get_chat_user_org_chart", { userId });
      setOrgState({ status: "success", value, issue: "" });
    } catch (error) {
      setOrgState({ status: "error", value: null, issue: readAppError(error, t("profile-hover.profileUnavailable")).message });
    }
  };

  const runProfileAction = async (action: Exclude<ProfileAction, null>) => {
    setActionState(action);
    setActionIssue("");
    try {
      if (action === "chat") await onOpenChat(userId);
      else await onStartCall(userId, action === "video");
    } catch (error) {
      setActionIssue(readAppError(error, t("profile-hover.profileUnavailable")).message);
    } finally {
      setActionState(null);
    }
  };

  return <div
    className="fixed inset-0 z-[100] flex animate-profile-dialog-backdrop items-center justify-center bg-overlay-modal p-3 sm:p-5 motion-reduce:animate-none"
    role="presentation"
    onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}
  >
    <section
      ref={dialogRef}
      className="flex h-[min(520px,82dvh)] w-[min(76vw,720px)] max-w-none animate-profile-dialog-enter flex-col overflow-hidden rounded-lg border border-line bg-profile-dialog-background text-app-text shadow-2xl focus:outline-none motion-reduce:animate-none max-lg:w-[min(86vw,680px)] max-sm:w-[calc(100vw-24px)] max-sm:rounded-md"
      role="dialog"
      aria-modal="true"
      aria-labelledby="user-profile-title"
      tabIndex={-1}
      onKeyDown={handleDialogKeyDown}
    >
      <header className="relative flex min-h-[150px] shrink-0 items-start gap-6 border-b border-line px-6 pb-4 pt-5 max-lg:min-h-[142px] max-lg:gap-5 max-lg:px-6 max-lg:pt-5 max-sm:min-h-0 max-sm:gap-4 max-sm:px-5 max-sm:pb-4 max-sm:pt-6">
        <div className="relative size-[88px] shrink-0 rounded-full bg-surface-1 text-xl font-semibold text-muted max-lg:size-20 max-sm:size-16 max-sm:text-lg">
          {photoState === "loading" && <Skeleton className="absolute inset-0 rounded-full" />}
          <ProfilePhoto
            userId={userId}
            displayName={displayName}
            onPhotoStateChange={setPhotoState}
            className={`absolute inset-0 size-full rounded-full object-cover transition-opacity duration-150 ${photoState === "loading" ? "opacity-0" : "opacity-100"}`}
            fallback={<span className={`absolute inset-0 grid place-items-center rounded-full bg-surface-3 transition-opacity duration-150 ${photoState === "loading" ? "opacity-0" : "opacity-100"}`}>{profileInitials(displayName)}</span>}
          />
          {availability
            ? <PresenceIndicator presence={availability} label={presenceLabel} variant="avatar" placement="avatar" ringClassName="border-profile-dialog-background" />
            : presenceLoading && <span className="absolute bottom-0 right-0 z-10 grid size-presence-badge-avatar place-items-center rounded-full ring-2 ring-profile-dialog-background"><Skeleton className="size-full rounded-full" /></span>}
        </div>

        <div className="min-w-0 flex-1 pt-1 max-sm:pt-0">
          <h2 id="user-profile-title" className="m-0 break-words text-[22px] font-bold leading-tight tracking-[-0.02em] max-lg:text-xl max-sm:text-lg">
            {loadingProfile && !profile ? <Skeleton className="mt-2 h-8 w-64 max-sm:h-6 max-sm:w-40" /> : displayName}
          </h2>
          <div className="mt-2 min-h-5 text-[14px] leading-5 text-muted max-sm:mt-1 max-sm:text-xs">
            {department || title || (loadingProfile ? <Skeleton className="mt-1 h-4 w-56 max-sm:w-36" /> : <span>&nbsp;</span>)}
          </div>
          <div className="mt-2 flex items-center gap-3" aria-label={t("profile-hover.profileActions")}>
            <ProfileActionButton label={t("profile-hover.chat")} busy={actionState === "chat"} disabled={actionState !== null} onClick={() => void runProfileAction("chat")}><MessageCircle /></ProfileActionButton>
            <ProfileActionButton label={t("profile-hover.org")} busy={orgState.status === "loading"} disabled={orgState.status === "loading"} onClick={() => void openOrganization()}><Network /></ProfileActionButton>
            <ProfileActionButton label={t("profile-hover.video")} busy={actionState === "video"} disabled={actionState !== null} onClick={() => void runProfileAction("video")}><Video /></ProfileActionButton>
            <ProfileActionButton label={t("profile-hover.audio")} busy={actionState === "audio"} disabled={actionState !== null} onClick={() => void runProfileAction("audio")}><Phone /></ProfileActionButton>
            <span className="grid size-7 place-items-center text-microsoft-blue" aria-label={t("profile-hover.linkedin")} title={t("profile-hover.linkedin")}><span className="grid size-3.5 place-items-center rounded-[1px] bg-microsoft-blue text-[10px] font-bold leading-none text-surface-1">in</span></span>
          </div>
          {profileIssue && !profile && <p className="mb-0 mt-2 max-w-2xl text-xs text-danger" role="alert">{profileIssue}</p>}
          {actionIssue && <p className="mb-0 mt-1 text-xs text-danger" role="alert">{actionIssue}</p>}
        </div>

        <button
          ref={closeRef}
          type="button"
          className="absolute right-4 top-4 grid size-7 shrink-0 cursor-pointer place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright max-sm:right-3 max-sm:top-3"
          aria-label={t("profile-hover.close")}
          onClick={onClose}
        ><X size={16} /></button>
      </header>

      <nav className="flex min-h-11 shrink-0 gap-6 border-b border-line px-6 max-lg:min-h-10 max-lg:px-6 max-sm:gap-5 max-sm:px-5" role="tablist" aria-label={t("profile-hover.profileSections")}>
        {(["overview", "profile"] as const).map((value) => <button
          key={value}
          type="button"
          role="tab"
          id={`user-profile-tab-${value}`}
          aria-controls="user-profile-panel"
          className={`relative min-h-11 cursor-pointer px-1 text-[15px] font-medium transition-colors duration-100 focus-visible:outline-2 focus-visible:outline-brand-bright max-lg:min-h-10 max-sm:text-sm ${tab === value ? "text-brand-bright after:absolute after:inset-x-0 after:bottom-0 after:h-0.5 after:rounded-t-full after:bg-brand-bright" : "text-app-text hover:text-brand-bright"}`}
          aria-selected={tab === value}
          tabIndex={tab === value ? 0 : -1}
          onClick={() => setTab(value)}
        >{value === "overview" ? t("profile-hover.overview") : t("profile-hover.profile")}</button>)}
      </nav>

      <div id="user-profile-panel" className="min-h-0 flex-1 overflow-y-auto px-6 py-4 max-sm:px-5" role="tabpanel" aria-labelledby={`user-profile-tab-${tab}`} aria-live="polite">
        {orgOpen ? <section aria-labelledby="user-profile-org-title" className="flex flex-col gap-4">
          <div className="flex items-center justify-between gap-3"><h3 id="user-profile-org-title" className="m-0 text-base font-semibold">{t("profile-hover.orgChart")}</h3><button type="button" className="cursor-pointer text-sm text-brand-bright hover:underline" onClick={() => setOrgOpen(false)}>{t("profile-hover.backToProfile")}</button></div>
          {orgState.status === "loading" ? <div className="flex flex-col gap-3" role="status" aria-label={t("profile-hover.loadingOrg")}><ContactSkeleton /><ContactSkeleton /><ContactSkeleton /></div>
            : orgState.status === "error" ? <div role="alert" className="flex items-center gap-3 text-sm text-danger">{orgState.issue}<button type="button" className="cursor-pointer text-brand-bright" onClick={() => { setOrgState({ status: "idle", value: null, issue: "" }); void openOrganization(); }}>{t("profile-hover.retry")}</button></div>
              : <div className="flex flex-col gap-3">
                {orgState.value?.manager && <OrgPersonRow person={orgState.value.manager} label={t("profile-hover.manager")} unknownUser={t("profile-hover.unknownUser")} />}
                <OrgPersonRow person={{ id: userId, displayName, jobTitle: title || null }} label={t("profile-hover.thisPerson")} unknownUser={t("profile-hover.unknownUser")} />
                {(orgState.value?.directReports ?? []).map((person) => <OrgPersonRow key={person.id} person={person} label={t("profile-hover.directReport")} unknownUser={t("profile-hover.unknownUser")} />)}
                {!orgState.value?.manager && !orgState.value?.directReports.length && <p className="m-0 text-sm text-muted">{t("profile-hover.noOrg")}</p>}
              </div>}
        </section> : tab === "overview" ? <div className="flex flex-col gap-5 max-sm:gap-4">
          <section className="rounded-md border border-line bg-transparent px-3 py-4" aria-label={t("profile-hover.availability")}>
            <div className="flex min-h-11 items-center gap-3">
              {availability
                ? <PresenceIndicator presence={availability} label={presenceLabel} variant="status" />
                : presenceLoading
                  ? <Skeleton className="size-5 shrink-0 rounded-full" />
                  : <Clock3 className="size-5 shrink-0 text-muted" aria-hidden="true" />}
              <div className="min-w-0 flex-1">
                {availability
                  ? <p className="m-0 text-[14px] font-semibold leading-5 max-sm:text-sm">{presenceLabel}</p>
                  : presenceLoading
                    ? <Skeleton className="h-5 w-40 max-sm:w-36" />
                    : <p className="m-0 text-[14px] font-semibold leading-5 max-sm:text-sm">{presenceIssue ? t("profile-hover.presenceUnavailable") : t("profile-hover.statusUnavailable")}</p>}
                {availability
                  ? <p className="m-0 mt-0.5 text-xs leading-4 text-muted max-sm:text-xs">{t("profile-hover.currentPresence")}</p>
                  : presenceLoading
                    ? <Skeleton className="mt-1 h-4 w-56 max-sm:w-48" />
                    : <p className="m-0 mt-0.5 text-xs leading-4 text-muted max-sm:text-xs">{presenceIssue || t("profile-hover.teamsPresenceUnavailable")}</p>}
              </div>
            </div>
          </section>

          <section aria-labelledby="user-profile-contact-title">
          <h3 id="user-profile-contact-title" className="mb-4 mt-0 text-base font-semibold max-sm:mb-3 max-sm:text-sm">{t("profile-hover.contactTitle")}</h3>
            {loadingProfile ? <div className="grid grid-cols-3 gap-x-8 gap-y-7 max-lg:grid-cols-2 max-md:grid-cols-1" aria-label={t("profile-hover.loadingContact")} role="status">
              <ContactSkeleton />
              <ContactSkeleton />
              <ContactSkeleton />
            </div> : profileStateForUser === "error" && !profile ? <div className="flex min-h-28 flex-col items-start justify-center gap-3" role="alert">
              <p className="m-0 text-sm text-danger">{profileIssue}</p>
              <button type="button" className="inline-flex min-h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-sm font-medium text-app-text transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-brand-bright" onClick={() => void loadProfile()}>
                <RefreshCw size={14} /> {t("profile-hover.retry")}
              </button>
            </div> : <>
              {profileIssue && <p className="mb-5 mt-0 rounded-md border border-warning-border bg-warning-subtle px-3 py-2 text-xs text-warning" role="status">{t("profile-hover.savedDataVisible")} {t("profile-hover.refreshFailed")} {profileIssue}</p>}
              {noContactData ? <p className="m-0 text-base text-muted">{t("profile-hover.teamsNotReported")}</p> : <div className="grid grid-cols-3 gap-x-8 gap-y-7 max-lg:grid-cols-2 max-md:grid-cols-1">
                <ProfileInfoItem icon={<Mail size={21} />} label={t("profile-hover.email")} value={email || t("profile-hover.noContactData")} href={email ? `mailto:${email}` : undefined} />
                <ProfileInfoItem icon={<MessageCircle size={21} />} label={t("profile-hover.chat")} value={principal || t("profile-hover.noContactData")} />
                <ProfileInfoItem icon={<BriefcaseBusiness size={21} />} label={t("profile-hover.department")} value={department || t("profile-hover.noContactData")} />
              </div>}
            </>}
          </section>
        </div> : <section aria-labelledby="user-profile-details-title">
          <h3 id="user-profile-details-title" className="mb-4 mt-0 text-base font-semibold max-sm:text-sm">{t("profile-hover.profile")}</h3>
          {loadingProfile ? <div className="grid grid-cols-2 gap-x-10 gap-y-7 max-md:grid-cols-1" role="status" aria-label={t("profile-hover.profileLoading")}><ContactSkeleton /><ContactSkeleton /><ContactSkeleton /></div>
            : profileStateForUser === "error" && !profile ? <div className="flex min-h-28 flex-col items-start justify-center gap-3" role="alert"><p className="m-0 text-sm text-danger">{profileIssue}</p><button type="button" className="inline-flex min-h-9 cursor-pointer items-center gap-2 rounded-md border border-line bg-surface-2 px-3 text-sm font-medium text-app-text hover:bg-surface-3" onClick={() => void loadProfile()}><RefreshCw size={14} /> {t("profile-hover.retry")}</button></div>
              : <div className="grid grid-cols-2 gap-x-10 gap-y-7 max-md:grid-cols-1">
                <ProfileInfoItem icon={<BriefcaseBusiness size={21} />} label={t("profile-hover.jobTitle")} value={title || t("profile-hover.noContactData")} />
                <ProfileInfoItem icon={<BriefcaseBusiness size={21} />} label={t("profile-hover.department")} value={department || t("profile-hover.noContactData")} />
                <ProfileInfoItem icon={<Mail size={21} />} label={t("profile-hover.email")} value={email || t("profile-hover.noContactData")} />
              </div>}
        </section>}
      </div>
    </section>
  </div>;
}

function Skeleton({ className }: { className: string }) {
  return <span className={`block animate-pulse rounded bg-surface-3 motion-reduce:animate-none ${className}`} aria-hidden="true" />;
}

function ProfileActionButton({ label, children, busy = false, disabled = false, onClick }: {
  label: string;
  children: ReactNode;
  busy?: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return <button type="button" aria-label={label} title={label} disabled={disabled} onClick={onClick}
    className="grid size-7 cursor-pointer place-items-center rounded-sm text-muted transition-colors duration-150 hover:bg-surface-2 hover:text-app-text focus-visible:outline-2 focus-visible:outline-brand-bright disabled:cursor-wait disabled:opacity-60 [&_svg]:size-4 [&_svg]:stroke-[1.5]">
    {busy ? <LoaderCircle className="animate-spin motion-reduce:animate-none" /> : children}
  </button>;
}

function OrgPersonRow({ person, label, unknownUser }: { person: OrgChartPerson; label: string; unknownUser: string }) {
  return <div className="flex items-center gap-3 rounded-md border border-line px-3 py-2.5">
    <span className="grid size-9 shrink-0 place-items-center rounded-full bg-surface-3 text-xs font-semibold text-muted">{profileInitials(person.displayName || "?")}</span>
    <span className="min-w-0"><span className="block text-xs text-muted">{label}</span><span className="block truncate text-sm font-medium">{person.displayName || unknownUser}</span>{person.jobTitle && <span className="block truncate text-xs text-muted">{person.jobTitle}</span>}</span>
  </div>;
}

function ContactSkeleton() {
  return <div className="flex min-h-11 items-start gap-4 pl-2 max-sm:gap-3 max-sm:pl-1">
    <Skeleton className="mt-1 size-4 shrink-0 rounded" />
    <div className="flex-1">
      <Skeleton className="h-4 w-16" />
      <Skeleton className="mt-1.5 h-5 w-52 max-w-full" />
    </div>
  </div>;
}

function ProfileInfoItem({ icon, label, value, href }: {
  icon: ReactNode;
  label: string;
  value: string;
  href?: string;
}) {
  return <div className="flex min-h-11 min-w-0 items-start gap-4 pl-2 max-sm:gap-3 max-sm:pl-1">
    <span className="mt-1 shrink-0 text-muted [&_svg]:size-4" aria-hidden="true">{icon}</span>
    <div className="min-w-0">
      <p className="m-0 text-xs leading-4 text-muted">{label}</p>
      {href
        ? <a className="mt-0.5 block break-words text-sm leading-5 text-link underline-offset-2 hover:underline focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-brand-bright" href={href}>{value}</a>
        : <p className="m-0 mt-0.5 break-words text-sm leading-5">{value}</p>}
    </div>
  </div>;
}

function profileInitials(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length < 2) return (words[0] ?? "?").slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[words.length - 1][0]}`.toUpperCase();
}
