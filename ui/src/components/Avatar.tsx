import { useLocale } from "../i18n/LocaleProvider";
import type { CSSProperties, ReactNode } from "react";
import {
  ArrowRightRegular,
  CallConnectingRegular,
  PresenceAvailable16Filled,
  PresenceAvailable16Regular,
  PresenceAway16Filled,
  PresenceBusy16Filled,
  PresenceDnd16Filled,
  PresenceOffline16Regular,
} from "@fluentui/react-icons";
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
type PresenceIndicatorVariant = "avatar" | "compact" | "status" | "profile";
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

const badgeVariantClasses: Record<PresenceIndicatorVariant, string> = {
  avatar: "size-presence-badge-avatar",
  compact: "size-presence-badge-compact",
  status: "size-presence-badge-status",
  profile: "size-5",
};

const symbolSizeClasses: Record<PresenceIndicatorVariant, string> = {
  avatar: "size-2",
  compact: "size-2.5",
  status: "size-3.5",
  profile: "size-4",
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
  const isBusyGlyph = presence === "busy" || presence === "in-call" || presence === "in-meeting";
  const isOutOfOfficeAvailableGlyph = presence === "out-of-office-available";
  const hasDarkGlyph = isAwayGlyph || isDndGlyph || isOnlineGlyph;
  const symbolSize = symbolSizeClasses[variant];
  const borderColor = isUnknown ? "border-presence-unknown-background" : ringClassName;
  const needsCustomBadge = !isBusyGlyph && !isOffline && !hasDarkGlyph && !isOutOfOfficeAvailableGlyph;
  const symbolColor = "text-surface-1";
  const badgeSurface = isOffline
    ? "border-0 bg-presence-offline-badge-background"
    : needsCustomBadge
      ? `border-2 ${borderColor} ${presenceBackground[presence]}`
      : hasDarkGlyph ? "border-0 bg-presence-symbol-ink" : "border-0 bg-transparent";
  return <i
    className={`box-border inline-grid shrink-0 place-items-center overflow-hidden rounded-full ${badgeVariantClasses[variant]} ${placementClasses[placement]} ${badgeSurface}`}
    role="img"
    aria-label={label}
    title={label}
    data-presence-variant={variant}
    data-presence-state={presence}
  >
    {isBusyGlyph && <PresenceBusy16Filled className="size-full text-presence-busy-background" />}
    {isOnlineGlyph && <PresenceAvailable16Filled className="size-full text-presence-online-background" />}
    {isOutOfOfficeAvailableGlyph && <PresenceAvailable16Regular className="size-full text-presence-online-background" />}
    {isAwayGlyph && <PresenceAway16Filled className="size-full text-presence-away-background" />}
    {isDndGlyph && <PresenceDnd16Filled className="size-full text-presence-dnd-background" />}
    {isOffline && <PresenceOffline16Regular className="size-full text-muted" />}
    {(presence === "out-of-office" || presence === "out-of-office-in-call") && <span className="relative grid size-full place-items-center">
      <ArrowRightRegular className={`${symbolSize} block ${symbolColor}`} />
      {presence === "out-of-office-in-call" && <CallConnectingRegular className="absolute -right-px -top-px size-1.5 rounded-full bg-presence-oof-background p-px text-surface-1" />}
    </span>}
  </i>;
}
