import {
  Alert20Regular,
  Apps20Regular,
  CalendarMonth20Regular,
  Call20Regular,
  Chat20Filled,
  Chat20Regular,
  ChevronLeft20Regular,
  ChevronRight20Regular,
  Cloud20Regular,
  PeopleCommunity24Regular,
  PeopleTeam20Regular,
  Settings20Regular,
} from "@fluentui/react-icons";

const glyphs = {
  chevronLeft: ChevronLeft20Regular,
  chevronRight: ChevronRight20Regular,
  community: PeopleCommunity24Regular,
  activity: Alert20Regular,
  teams: PeopleTeam20Regular,
  calendar: CalendarMonth20Regular,
  chat: Chat20Regular,
  chatSelected: Chat20Filled,
  calls: Call20Regular,
  cloud: Cloud20Regular,
  apps: Apps20Regular,
  settings: Settings20Regular,
} as const;

export type AppNavigationGlyph = keyof typeof glyphs;

export function AppNavigationIcon({ glyph, className = "size-5" }: { glyph: AppNavigationGlyph; className?: string }) {
  const Icon = glyphs[glyph];
  return <Icon className={className} aria-hidden="true" focusable="false" />;
}
