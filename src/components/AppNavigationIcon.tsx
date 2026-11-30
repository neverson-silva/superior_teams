import {
  Alert24Filled,
  Alert24Regular,
  Apps24Regular,
  CalendarMonth24Filled,
  CalendarMonth24Regular,
  Call24Regular,
  Chat24Filled,
  Chat24Regular,
  ChevronLeft20Regular,
  ChevronRight20Regular,
  Cloud24Regular,
  PeopleTeam24Filled,
  PeopleTeam24Regular,
  Settings24Filled,
  Settings24Regular,
} from "@fluentui/react-icons";
import { VivaEngageIcon } from "./VivaEngageIcon";

const glyphs = {
  chevronLeft: ChevronLeft20Regular,
  chevronRight: ChevronRight20Regular,
  activity: Alert24Regular,
  activitySelected: Alert24Filled,
  teams: PeopleTeam24Regular,
  teamsSelected: PeopleTeam24Filled,
  calendar: CalendarMonth24Regular,
  calendarSelected: CalendarMonth24Filled,
  chat: Chat24Regular,
  chatSelected: Chat24Filled,
  calls: Call24Regular,
  cloud: Cloud24Regular,
  apps: Apps24Regular,
  settings: Settings24Regular,
  settingsSelected: Settings24Filled,
} as const;

export type AppNavigationGlyph = keyof typeof glyphs | "engage";

export function AppNavigationIcon({ glyph, className = "size-6" }: { glyph: AppNavigationGlyph; className?: string }) {
  if (glyph === "engage") return <VivaEngageIcon className={className} />;
  const Icon = glyphs[glyph];
  return <Icon className={className} aria-hidden="true" focusable="false" />;
}
