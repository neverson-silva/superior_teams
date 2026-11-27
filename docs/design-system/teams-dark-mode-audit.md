# Teams Dark Mode audit — runtime evidence and implementation status

**Status: partial audit and first measured typography correction.** The current evidence is limited to the authenticated Teams web client in a group-chat view. It is not evidence of pixel parity across Teams desktop, individual chats, every ChatList state, or interactive components.

## What was inspected

- The installed Microsoft Teams desktop app was inspected with REA. Build `26304.1206.5384.1209` runs on Microsoft Edge WebView `157.0.4341.57` on macOS arm64. Its native accessibility tree exposed only a WebView container, so page-level computed styles were unavailable.
- After the user signed into Teams web in the isolated Vivaldi audit profile, REA listed the exact `https://teams.cloud.microsoft` page and inspected its DOM structure with sensitive text disabled. REA reported a policy-filtered accessibility tree; no message text or storage values are retained here.
- Read-only CDP `Runtime.evaluate` queries returned computed CSS values and bounds for selected structural elements only. They did not capture message text, names, or DOM HTML.
- `CSS.getPlatformFontsForNode` returned no platform-font records for sampled title and message nodes. The effective rendered typeface therefore remains unverified.
- Full structured evidence is in [`teams-dark-mode-runtime-evidence.json`](./teams-dark-mode-runtime-evidence.json). Original screenshots contain private chat content and are not stored in the repository.

## Environment and comparison limits

| Property | Teams web observation | Teams desktop observation |
|---|---|---|
| App/runtime | Vivaldi 8.3.4191.47 / Chromium 156.0.8078.110 | Teams 26304.1206.5384.1209 / Edge WebView 157.0.4341.57 |
| Platform | macOS user session; browser UA reports macOS | macOS arm64 |
| Theme | `theme-darkV2` | Dark appearance observed visually |
| Viewport | 1318 × 932 CSS px, DPR 1, visual viewport scale 1 | 1512 × 882 captured window; internal viewport unknown |
| Zoom / system text scaling | Browser zoom and OS text scaling unknown | Unknown |
| Conversation type | Group chat | Not established |

These captures are not normalized. The viewport `scale` property does not establish browser zoom. No screenshot pixel diff is claimed.

## Direct runtime observations

### Typography

| Element | Teams web computed values | SuperiorTeams before correction | Status |
|---|---|---|---|
| Message body | 14px, weight 400, line-height 20.0004px; letter spacing normal | 13px, weight 400, line-height 18.2px | Corrected to 14px / 20px |
| Message body family | `-apple-system, system-ui, Segoe UI, system-ui, Apple Color Emoji, Segoe UI Emoji, sans-serif` | `Segoe UI Variable, Segoe UI, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, sans-serif` | Declared stack aligned to observed computed stack; effective font still unknown |
| Chat title | 18px, weight 700, line-height 25.7148px | Not yet measured in a matched local capture | Pending |

Teams web reported 62 `@font-face` definitions. `Segoe UI Web (West European)` weight 400 was reported loaded, while other weights were unloaded or errored. This does **not** prove which face rendered the inspected glyphs: the platform-font query returned empty arrays. No proprietary font files were copied.

### Message geometry and colors

| Element/state | Teams web computed values | SuperiorTeams source | Status |
|---|---|---|---|
| Page body | background `rgb(20, 20, 20)`, white text | App background differs by role and is not yet compared at a matched root element | Pending |
| Incoming message | background `rgb(41, 41, 41)`, text `rgb(255, 255, 255)`, padding `6px 15px 8px`, radius 6px | `--message-incoming: #292929`, `--message-incoming-text: #FFFFFF`; semantic padding/radius tokens carry the measured values | Source token values match; local runtime computed-style capture is pending |
| Outgoing message | background `rgb(43, 43, 64)` | `--message-outgoing: #2B2B40` | Background matches |
| Message vertical spacing | Adjacent grouped bodies were 2px apart with 0px body margin; a separate non-group sample declared 21px bottom margin | Same-sender token changed to 2px; section spacing remains 16px | Group gap matches the measured sample; non-group runtime comparison pending |
| Message pane | 930 × 787 CSS px in the observed viewport | Not captured under the same viewport | Not comparable |

The inspected `chat-pane-message` elements were 14px / 20.0004px, regular weight, and used `word-break: break-word`. A group-chat message can be transparent when it is not the visual head of a group; its adjacent grouped message had a zero bottom margin. These samples must not be generalized to every message type.

### Chat navigation structure

The current Teams tree inspection exposed structural `role=treeitem` elements at width 288px, including 32px and 128px high containers. A rendered conversation-row sample measured 288 × 52px with a 36 × 36px avatar and 12px right padding. It is not identified as a particular direct/group or unread state, so a full taxonomy for selected, unread, muted, direct, and group rows is still required before changing ChatList dimensions.

### Theme variables

The following root custom properties were directly observed in the Teams web page: `--themeLoadingScreenColor: #1f1f1f`, `--themeTitleBarBackgroundColor: #0a0a0a`, `--themeColor: #FFF`, `--themeBackgroundColor: #141414`, and `--themeCarouselTextColor: #adadad`. They are app-level values, not a complete component palette. Other declared project colors remain project tokens unless individually measured.

## Implementation made from observed values

`src/styles.css` now sets the chat font stack to the computed message stack and the message body token to 14px / 20px. It also defines semantic message padding, incoming text color, and corner-radius tokens from the sampled Teams web values. Outgoing grouped bubble corners flatten along the joining edge. Incoming bubbles keep a 2px top-left tip at the user's request; this intentionally differs from the measured grouped incoming shape, whose joined left corners were square. The same-sender vertical gap token is 2px based on measured adjacent body bounds. Incoming/outgoing background colors were left as-is because their source values already equal the sampled Teams web computed backgrounds. The change uses semantic Tailwind theme tokens; no arbitrary CSS values were added to the component.

The independent source inventory is generated by `npm run audit:design-system` and lives at [`superiorteams-dark-source-inventory.json`](./superiorteams-dark-source-inventory.json). Its values represent SuperiorTeams declarations; it must not be read as Teams reference data.

## Divergence matrix and remaining work

| Area | Teams evidence | SuperiorTeams status | Next evidence needed |
|---|---|---|---|
| Chat body typography | 14px / 20.0004px and computed family stack | Token corrected to 14px / 20px and stack | Matched local screenshot, actual font resolution, long/short message samples |
| Incoming/outgoing colors | `#292929` / `#2B2B40` | Existing dark tokens match | Verify color-management and opacity at normalized viewport |
| Direct ChatList rows | One 288 × 52px row sample; row type/state not attributed | No matched local runtime comparison | Inspect direct rows and selected/unread/muted/hover states |
| Group ChatList rows | Same generic row sample; group state not attributed | No matched local runtime comparison | Separate headers from rows and measure each state |
| Individual chat | Not observed in current web view | Existing implementation not benchmarked | One-to-one chat view with message, reply, reactions, attachments and composer |
| Group chat | Message style and some geometry measured | Partial | Additional grouped/first/last/system states and header/composer |
| Icons and SVG geometry | Not measured | No comparison | Inspect computed SVG size, stroke/fill and bounds without retaining user text |
| Focus/hover/pressed states | Not observed | No comparison | Capture states using authorized runtime inspection |
| Screenshots and pixel diff | No sanitized normalized pair | Not performed | Use same viewport and synthetic/sanitized content in both clients |

## Validation history

After changing the chat typography tokens:

- `npm run check:theme`: passed.
- `npm run audit:design-system`: passed; regenerated the 207-variable source inventory and linked the separate runtime evidence file.
- `npm run build`: passed.
- `npm run test:message-text-spacing`: passed, 4/4.
- `npm run test:message-layout`: passed (8/8) after updating stale assertions to the semantic class names, adding grouped-bubble corner tests, and checking the measured chat tokens. The message grouping rules are unchanged; the measured grouped-gap token is now 2px.

Other existing suites were run in the earlier preparatory pass: message scroll 7/7, reaction state 6/6, notification policy 6/6 passed. That pass also observed baseline failures in message preview (one separator expectation) and chat avatar regression (one stale badge-class expectation). These are outside this typography token change and remain unaddressed.

## Privacy and limitations

- The browser page contained real workplace conversations. The repository contains no captured message bodies, chat titles, user names, credentials, cookies, storage values, or original screenshots.
- REA's passive page inspection is policy-filtered and cannot establish the unavailable accessibility text or inaccessible resources. Only the evidence ID and privacy-safe structural count are recorded.
- The browser session is Teams web, while the user's screenshot reference was Teams desktop. Runtime values may differ across these versions.
- The audit is incomplete: no individual chat, normalized screenshots, pixel diffs, full ChatList state inventory, SVG measurements, pseudo-element values, or interaction states have been validated yet.
