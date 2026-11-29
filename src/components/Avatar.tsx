import { useLocale } from "../i18n/LocaleProvider";
import type { CSSProperties, ReactNode } from "react";
import { ArrowRight, PhoneCall } from "lucide-react";
import busyPresence from "../assets/presence/teams-busy.png";
import { presenceLabel as localizedPresenceLabel } from "../features/chat/presence-display";

export type AvatarPresence =
  | "online"
  | "busy"
  | "in-call"
  | "in-meeting"
  | "dnd"
  | "presenting"
  | "focusing"
  | "away"
  | "be-right-back"
  | "available-idle"
  | "inactive"
  | "offline"
  | "appear-offline"
  | "out-of-office"
  | "out-of-office-available"
  | "out-of-office-in-call"
  | "unknown";

type AvatarSize = "sm" | "md" | "lg" | "xl" | "chat" | "chat-list" | "chat-header";
type PresenceIndicatorVariant = "avatar" | "compact" | "status";
type PresencePlacement = "avatar" | "inline";

const avatarSizes: Record<AvatarSize, string> = {
  sm: "size-7 text-[10px]",
  md: "size-[38px] text-[13px]",
  lg: "size-[46px] text-[15px]",
  xl: "size-[60px] text-[19px]",
  chat: "size-avatar-chat text-xs",
  "chat-list": "size-avatar-chat-list text-xs",
  "chat-header": "size-avatar-chat-header text-sm",
};

export function Avatar({
  initials,
  color,
  size = "md",
  presence,
  presenceLabel,
  presenceRingClassName = "border-surface-1",
  showPresence = true,
  children,
}: {
  initials: string;
  color: string;
  size?: AvatarSize;
  presence?: AvatarPresence;
  presenceLabel?: string;
  presenceRingClassName?: string;
  showPresence?: boolean;
  children?: ReactNode;
}) {
  const locale = useLocale().locale;
  const style = { "--avatar-color": color } as CSSProperties;
  return (
    <span className={`relative inline-grid shrink-0 place-items-center rounded-full bg-[var(--avatar-color)] font-semibold tracking-[-0.03em] text-text-on-accent ${avatarSizes[size]}`} style={style} aria-label={initials} data-avatar-size={size}>
      {children ?? initials}
      {showPresence && presence && <PresenceIndicator
        presence={presence}
        label={presenceLabel ?? localizedPresenceLabel(presence, locale)}
        variant="avatar"
        placement="avatar"
        ringClassName={presenceRingClassName}
      />}
    </span>
  );
}

const presenceBackground: Record<AvatarPresence, string> = {
  online: "bg-presence-online-background",
  busy: "bg-presence-busy-background",
  "in-call": "bg-presence-busy-background",
  "in-meeting": "bg-presence-busy-background",
  dnd: "bg-presence-dnd-background",
  presenting: "bg-presence-dnd-background",
  focusing: "bg-presence-dnd-background",
  away: "bg-presence-away-background",
  "be-right-back": "bg-presence-away-background",
  "available-idle": "bg-presence-away-background",
  inactive: "bg-presence-away-background",
  offline: "bg-presence-offline-background",
  "appear-offline": "bg-presence-offline-background",
  "out-of-office": "bg-presence-oof-background",
  "out-of-office-available": "bg-presence-oof-background",
  "out-of-office-in-call": "bg-presence-oof-background",
  unknown: "bg-transparent",
};

// These small, state-specific glyphs come from the installed Teams asset
// catalog. Reuse the same artwork in the list, header, messages and profile.
const presenceArtwork: Partial<Record<AvatarPresence, string>> = {
  busy: busyPresence,
  "in-call": busyPresence,
  "in-meeting": busyPresence,
};

const badgeVariantClasses: Record<PresenceIndicatorVariant, string> = {
  avatar: "size-presence-badge-avatar",
  compact: "size-presence-badge-compact",
  status: "size-presence-badge-status",
};

const symbolSizeClasses: Record<PresenceIndicatorVariant, string> = {
  avatar: "size-2",
  compact: "size-2.5",
  status: "size-3.5",
};

const placementClasses: Record<PresencePlacement, string> = {
  avatar: "absolute bottom-0 right-0 z-10",
  inline: "relative",
};

export function PresenceIndicator({
  presence,
  label,
  variant = "compact",
  placement = "inline",
  ringClassName = "border-surface-1",
}: {
  presence: AvatarPresence;
  label: string;
  variant?: PresenceIndicatorVariant;
  placement?: PresencePlacement;
  ringClassName?: string;
}) {
  const isUnknown = presence === "unknown";
  const isOffline = presence === "offline" || presence === "appear-offline";
  const isAwayGlyph = presence === "away" || presence === "be-right-back" || presence === "available-idle" || presence === "inactive";
  const isDndGlyph = presence === "dnd" || presence === "presenting" || presence === "focusing";
  const isOnlineGlyph = presence === "online";
  const isOutOfOfficeAvailableGlyph = presence === "out-of-office-available";
  const hasDarkGlyph = isAwayGlyph || isDndGlyph;
  const artwork = presenceArtwork[presence];
  const symbolSize = symbolSizeClasses[variant];
  const borderColor = isUnknown ? "border-presence-unknown-background" : ringClassName;
  const needsCustomBadge = !artwork && !isOffline && !hasDarkGlyph && !isOnlineGlyph && !isOutOfOfficeAvailableGlyph;
  const symbolColor = "text-surface-1";
  const badgeSurface = isOffline
    ? "border-0 bg-presence-offline-badge-background"
    : needsCustomBadge
      ? `border-2 ${borderColor} ${presenceBackground[presence]}`
      : "border-0 bg-transparent";
  return <i
    className={`box-border inline-grid shrink-0 place-items-center overflow-hidden rounded-full ${badgeVariantClasses[variant]} ${placementClasses[placement]} ${badgeSurface}`}
    role="img"
    aria-label={label}
    title={label}
    data-presence-variant={variant}
    data-presence-state={presence}
  >
    {artwork && <img src={artwork} alt="" aria-hidden="true" draggable={false} className="block size-full object-contain" />}
    {isOnlineGlyph && <svg viewBox="0 0 16 16" className="block size-full" aria-hidden="true">
      <circle cx="8" cy="8" r="8" className="fill-presence-online-background" />
      <path d="m4.2 8.1 2.35 2.35 5.25-5.1" className="stroke-presence-symbol-ink" fill="none" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>}
    {isOutOfOfficeAvailableGlyph && <svg viewBox="0 0 16 16" className="block size-full" aria-hidden="true">
      <circle cx="8" cy="8" r="6.8" className="stroke-presence-online-background" fill="none" strokeWidth="1.7" />
      <path d="m4.4 8.1 2.2 2.2 4.95-4.8" className="stroke-presence-online-background" fill="none" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />
    </svg>}
    {isAwayGlyph && <svg viewBox="0 0 16 16" className="block size-full" aria-hidden="true">
      <circle cx="8" cy="8" r="8" className="fill-presence-away-background" />
      <path d="M8 3.75v4.6l2.6 1.65" className="stroke-presence-symbol-ink" fill="none" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>}
    {isDndGlyph && <svg viewBox="0 0 16 16" className="block size-full" aria-hidden="true">
      <circle cx="8" cy="8" r="8" className="fill-presence-dnd-background" />
      <path d="M4.5 8h7" className="stroke-presence-symbol-ink" fill="none" strokeWidth="2" strokeLinecap="round" />
    </svg>}
    {isOffline && <svg viewBox="0 0 16 16" className="block size-full text-muted" fill="none" aria-hidden="true">
      <circle cx="8" cy="8" r="7.1" stroke="currentColor" strokeWidth="1.3" />
      <path d="m6.15 6.15 3.7 3.7m0-3.7-3.7 3.7" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" />
    </svg>}
    {(presence === "out-of-office" || presence === "out-of-office-in-call") && <span className="relative grid size-full place-items-center">
      <ArrowRight className={`${symbolSize} block ${symbolColor}`} strokeWidth={2} />
      {presence === "out-of-office-in-call" && <PhoneCall className="absolute -right-px -top-px size-1.5 rounded-full bg-presence-oof-background p-px text-surface-1" strokeWidth={2.2} />}
    </span>}
  </i>;
}
