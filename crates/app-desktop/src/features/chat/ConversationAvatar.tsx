import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState } from "react";
import { AlertOffRegular, CalendarMonthRegular, PersonRegular } from "@fluentui/react-icons";
import { Avatar } from "../../components/Avatar";
import { ProfilePhoto } from "../../components/ProfilePhoto";
import { useAuthStore } from "../../stores/auth.store";
import { loadCustomChatAvatarPhoto, loadGroupAvatarMembers, type AvatarMember } from "./chat-avatars";
import { avatarPresentation } from "./avatar-presentation";
import { customAvatarRetryDelay } from "./chat-avatar-retry";
import { presenceKey, usePresenceStore } from "../../stores/presence.store";
import { conversationAvatarPresence, conversationPresenceUserId, describePresence } from "./presence-display";
import { useCurrentTeamsUserId } from "./useCurrentTeamsUserId";

export function ConversationAvatar({
  chatId, initials, color, size, group, meeting = false, members,
  hasCustomAvatar = false, avatarPhotoRef,
  presenceRingClassName = "border-surface-1",
  muted = false,
}: {
  chatId: string;
  initials: string;
  color: string;
  size: "md" | "lg" | "list";
  group: boolean;
  meeting?: boolean;
  members: AvatarMember[];
  hasCustomAvatar?: boolean;
  avatarPhotoRef?: string | null;
  presenceRingClassName?: string;
  muted?: boolean;
}) {
  const root = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  const [roster, setRoster] = useState<{ chatId: string; members: AvatarMember[] }>();
  const [customPhoto, setCustomPhoto] = useState<{ chatId: string; src: string | null }>();
  const [photoRetryState, setPhotoRetryState] = useState({ chatId, attempt: 0 });
  const currentUserId = useCurrentTeamsUserId();
  const { t, locale } = useLocale();
  const profileDisplayName = useAuthStore((state) => state.currentUserProfile?.displayName ?? null);
  const presenceUserId = conversationPresenceUserId(group, chatId, members.map((member) => member.userId), currentUserId);
  const peerPresence = usePresenceStore((state) => presenceUserId ? state.byUserId[presenceKey(presenceUserId)] : undefined);
  const presence = conversationAvatarPresence(group, peerPresence?.availability, peerPresence?.activity, peerPresence?.outOfOffice);
  const presenceLabel = group ? undefined : describePresence(peerPresence?.availability, peerPresence?.activity, peerPresence?.outOfOffice, locale);
  const identityReady = Boolean(currentUserId);
  const photoRetryAttempt = photoRetryState.chatId === chatId ? photoRetryState.attempt : 0;
  const visibleMembers = meeting ? [] : group
    ? identityReady ? members.filter((member) => !sameUserId(member.userId, currentUserId)) : []
    : members;
  const groupNeedsRoster = !meeting && group && identityReady && !visibleMembers.length;
  const shouldLoadCustomAvatar = !meeting && (hasCustomAvatar || Boolean(avatarPhotoRef));
  useEffect(() => {
    if (visible || !root.current) return;
    if (typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry?.isIntersecting) return;
      setVisible(true);
      observer.disconnect();
    }, { rootMargin: "96px" });
    observer.observe(root.current);
    return () => observer.disconnect();
  }, [visible]);

  useEffect(() => {
    if (!visible || !groupNeedsRoster) return;
    let active = true;
    void loadGroupAvatarMembers(chatId).then((members) => {
      if (!active) return;
      setRoster({ chatId, members });
    });
    return () => { active = false; };
  }, [chatId, groupNeedsRoster, visible]);

  useEffect(() => {
    if (!visible || !shouldLoadCustomAvatar) return;
    let active = true;
    let retryTimer: number | undefined;
    void loadCustomChatAvatarPhoto(chatId)
      .then((src) => { if (active) setCustomPhoto({ chatId, src }); })
      .catch(() => {
        if (!active) return;
        setCustomPhoto({ chatId, src: null });
        const delay = customAvatarRetryDelay(photoRetryAttempt);
        if (delay !== null) {
          retryTimer = window.setTimeout(() => setPhotoRetryState({ chatId, attempt: photoRetryAttempt + 1 }), delay);
        }
      });
    return () => {
      active = false;
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    };
  }, [chatId, photoRetryAttempt, shouldLoadCustomAvatar, visible]);

  const people = (groupNeedsRoster && roster?.chatId === chatId ? roster.members : visibleMembers)
    .filter((member) => !group || sameUserId(member.userId, currentUserId) === false);
  const groupPeople = people.slice(0, 4);
  const chatPhoto = customPhoto?.chatId === chatId ? customPhoto.src : null;
  const presentation = avatarPresentation({
    group,
    meeting,
    hasMembers: people.length > 0,
    hasCustomAvatar: shouldLoadCustomAvatar,
    hasCustomPhoto: Boolean(chatPhoto),
  });
  const groupGridLayout = groupPeople.length <= 1
    ? "grid-cols-1 grid-rows-1"
    : groupPeople.length === 2
      ? "grid-cols-2 grid-rows-1"
      : groupPeople.length === 3
        ? "grid-cols-3 grid-rows-1"
        : "grid-cols-2 grid-rows-2";
  return (
    <span ref={root} className="inline-flex shrink-0">
      <Avatar initials={initials} color={color} size={size === "lg" ? "chat-header" : size === "list" ? "chat-list" : "chat"} presence={muted ? undefined : presence} presenceLabel={presenceLabel} presenceRingClassName={presenceRingClassName} showPresence={!muted && !group && !meeting}>
        {muted ? (
          <span className="absolute inset-0 grid place-items-center rounded-[inherit] bg-surface-3 text-muted" aria-label={t("chat.avatar.muted")} title={t("chat.avatar.muted")}>
            <AlertOffRegular fontSize={size === "lg" ? 20 : 17} aria-hidden="true" />
          </span>
        ) : presentation === "meeting" ? (
          <span className="absolute inset-0 grid place-items-center rounded-[inherit] bg-brand text-text-on-accent" aria-hidden="true">
            <CalendarMonthRegular fontSize={size === "lg" ? 18 : 15} />
          </span>
        ) : visible && chatId === "48:notes" && currentUserId ? (
          <ProfilePhoto userId={currentUserId} displayName={profileDisplayName ?? initials} currentUser />
        ) : visible && presentation === "chat-photo" && chatPhoto ? (
          <img className="absolute inset-0 size-full rounded-[inherit] object-cover" src={chatPhoto} alt="" draggable={false} decoding="async" />
        ) : visible && presentation === "group-grid" ? (
          <span className={`absolute inset-0 grid ${groupGridLayout} gap-px overflow-hidden rounded-full bg-line`}>
            {groupPeople.map((member) => (
              <span key={member.userId} className="relative grid min-w-0 place-items-center overflow-hidden bg-surface-3 text-[9px] text-app-text">
                <GroupMemberAvatar member={member} />
              </span>
            ))}
          </span>
        ) : visible && presentation === "person-photo" ? <AvatarPhoto member={people[0]} fallback={initials} /> : undefined}
      </Avatar>
    </span>
  );
}

function normalizeUserId(userId: string) {
  return userId.trim().replace(/^8:orgid:/i, "").toLowerCase();
}

function sameUserId(left: string, right: string) {
  const normalizedLeft = normalizeUserId(left);
  const normalizedRight = normalizeUserId(right);
  return Boolean(normalizedLeft && normalizedRight && normalizedLeft === normalizedRight);
}

function AvatarPhoto({ member, fallback }: { member: AvatarMember; fallback?: string }) {
  const { userId, displayName } = member;
  const initials = displayName?.trim().split(/\s+/)
    .filter(Boolean).filter((_, index, words) => index === 0 || index === words.length - 1)
    .map((word) => Array.from(word)[0]?.toUpperCase()).join("");
  return <ProfilePhoto userId={userId} displayName={displayName} fallback={fallback || initials || <PersonRegular fontSize={24} className="size-3" />} />;
}

function GroupMemberAvatar({ member }: { member: AvatarMember }) {
  return <span className="grid size-full place-items-center">
    <AvatarPhoto member={member} />
  </span>;
}
