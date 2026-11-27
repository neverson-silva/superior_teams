# Calendar event appearance and status pill

## Findings

- **Live Teams observation (REA, macOS):** retained evidence `ev_0ce645bfac92c6def6a3a2409d1466dd91b42e0da8f7f8d84d68ff868ae28568` exposes `Tentative`, `OOF`, `Busy`, and `Free` independently from recurrence and Teams meeting location. Examples: `Review dados pluggy` is Tentative; `Almoço` and `Fora de Horário` are OOF; `Reunião com Neverson Bento da Silva` is Busy; all-day announcements are Free. The status pill therefore does not mean “online meeting.”
- **Live Teams screenshot (REA):** retained evidence `ev_0fd8c23283c6313c44e4f03884a61d4bf5e50abb097eec6cbcc0ea19b4cf1833` shows blue diagonal stripes for tentative events, pink diagonal stripes for OOF events, and solid colored stripes for Busy events. The OOF background remains in the blue/indigo calendar-color family; the pink is the status stripe, not the fill. The online-meeting and recurrence glyphs are separate.
- **Fresh macOS accessibility capture:** window 2438 of the signed-in Teams desktop app again exposed those same event labels. Its screenshot confirmed the OOF indigo fill with pink stripe. Hopper-based REA computed-style inspection could not run because macOS denied Hopper automation, so exact pixel colors and internal implementation details remain unknown.

## Source implementation checked into Rusty Teams

- `rusty-teams-main/crates/chatsvc/src/calendar.rs:34-42,384-391` defines and parses `showAs`; unknown source values default to Busy. Its test at `:990-1017` confirms Free, Tentative, OOF, and unknown-to-Busy parsing.
- `rusty-teams-main/crates/app-call-model/src/week_grid.rs:414-420` maps Free and Tentative separately, and Busy, OOF, and WorkingElsewhere to Busy. The test at `:713-726` asserts this mapping.
- `rusty-teams-main/crates/app/src/views/calendar_view.rs:68-72,867-887` uses 28% calendar-color fill for Busy, 12% for Free/Tentative, a 4 px full-height bar, hatching for Tentative, a solid bar for Busy, and no bar for Free.
- `rusty-teams-main/crates/app-call-model/src/week_grid.rs:248-267` chooses the calendar index; `rusty-teams-main/crates/app-base/src/theme.rs:400-407` assigns Outlook calendar index 0 the app accent and later calendars palette colors. Its test at `:420-428` verifies that palette selection.
- **Divergence:** Rusty normalizes OOF to Busy, so its pill is solid. The authorized Teams screenshot instead shows a pink hatched OOF stripe. SuperiorTeams follows that directly observed visual for OOF; the pink OOF mapping is observational/inferred, not source-confirmed as Rusty's internal rule.

## SuperiorTeams mapping

The Graph calendar adapter requests the documented `showAs`. The current integration loads the signed-in user's default Outlook calendar. Availability determines the shade within the calendar's purple palette and the leading stripe. Recurrence and meeting-online affordances remain independent.

| `showAs` | Fill | Leading stripe |
| --- | --- | --- |
| Busy | Strong indigo | Solid accent |
| Tentative | Soft violet | Diagonal accent |
| Out of office | Muted indigo | Diagonal pink |
| Free | Subtle violet | None |
| Working elsewhere | Medium indigo | Solid accent (Rusty-normalized appearance) |
| Missing/unknown | Muted violet | Solid neutral |

The semantic `calendar-event-*-fill` tokens set opaque backgrounds for the event cards in both themes. The calendar grids, agenda sidebar and month overflow list share this mapping. Hover keeps the availability shade visible.

## Limits

The retained REA evidence and fresh app accessibility labels establish the event-state distinctions; screenshots establish the visible stripe/fill correlation. They do not establish exact computed pixel values. No private API route was added or called. This turn did not obtain a new Hopper REA computed-style inspection because macOS blocked its automation permission.
