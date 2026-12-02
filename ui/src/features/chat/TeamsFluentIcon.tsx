import {
  Alert20Regular,
  AlertOff20Regular,
  Apps16Regular,
  ChevronRight20Regular,
  Delete20Regular,
  EyeOff20Regular,
  Flow20Regular,
  Link20Regular,
  MailUnread20Regular,
  MoreHorizontal20Regular,
  PresenceAvailable20Regular,
  Star20Regular,
  Video20Filled,
  WindowNew20Regular,
  type FluentIconsProps,
} from "@fluentui/react-icons";

const glyphs = {
  windowNew: WindowNew20Regular,
  mailUnread: MailUnread20Regular,
  star: Star20Regular,
  alertOff: AlertOff20Regular,
  alert: Alert20Regular,
  available: PresenceAvailable20Regular,
  apps: Apps16Regular,
  workflow: Flow20Regular,
  link: Link20Regular,
  delete: Delete20Regular,
  eyeOff: EyeOff20Regular,
  chevronRight: ChevronRight20Regular,
  moreHorizontal: MoreHorizontal20Regular,
  videoFilled: Video20Filled,
} as const;

type TeamsFluentIconProps = FluentIconsProps & {
  name: keyof typeof glyphs;
  size?: number;
};

export function TeamsFluentIcon({ name, size = 20, style, ...props }: TeamsFluentIconProps) {
  const Icon = glyphs[name];
  return <Icon aria-hidden="true" focusable="false" style={{ width: size, height: size, ...style }} {...props} />;
}
