---
name: SuperiorTeams Dark Canvas
colors:
  surface: '#131313'
  surface-dim: '#131313'
  surface-bright: '#393939'
  surface-container-lowest: '#0e0e0e'
  surface-container-low: '#1b1b1c'
  surface-container: '#202020'
  surface-container-high: '#2a2a2a'
  surface-container-highest: '#353535'
  on-surface: '#e5e2e1'
  on-surface-variant: '#c7c5d4'
  inverse-surface: '#e5e2e1'
  inverse-on-surface: '#303030'
  outline: '#908f9e'
  outline-variant: '#464652'
  surface-tint: '#c0c1ff'
  primary: '#c0c1ff'
  on-primary: '#1d1d8a'
  primary-container: '#5b5fc7'
  on-primary-container: '#eceaff'
  inverse-primary: '#4e52ba'
  secondary: '#c0c1ff'
  on-secondary: '#191794'
  secondary-container: '#3638ad'
  on-secondary-container: '#afb2ff'
  tertiary: '#c8c6c6'
  on-tertiary: '#303030'
  tertiary-container: '#6b6a6a'
  on-tertiary-container: '#eeebeb'
  error: '#ffb4ab'
  on-error: '#690005'
  error-container: '#93000a'
  on-error-container: '#ffdad6'
  primary-fixed: '#e1e0ff'
  primary-fixed-dim: '#c0c1ff'
  on-primary-fixed: '#05006d'
  on-primary-fixed-variant: '#3639a1'
  secondary-fixed: '#e1e0ff'
  secondary-fixed-dim: '#c0c1ff'
  on-secondary-fixed: '#05006c'
  on-secondary-fixed-variant: '#3436aa'
  tertiary-fixed: '#e4e2e1'
  tertiary-fixed-dim: '#c8c6c6'
  on-tertiary-fixed: '#1b1c1c'
  on-tertiary-fixed-variant: '#474747'
  background: '#131313'
  on-background: '#e5e2e1'
  surface-variant: '#353535'
  auth-banner:
    background: '#3b080d'
    border: '#8f1c26'
    foreground: '#fff5f5'
    muted: '#e6bfc2'
    icon: '#f2838b'
    button-background: '#29282b'
    button-border: '#656065'
    button-foreground: '#ffffff'
    button-hover: '#343236'
    focus: '#ffffff'
typography:
  display-lg:
    fontFamily: Plus Jakarta Sans
    fontSize: 24px
    fontWeight: '600'
    lineHeight: 32px
    letterSpacing: -0.015em
  headline-md:
    fontFamily: Plus Jakarta Sans
    fontSize: 18px
    fontWeight: '600'
    lineHeight: 24px
    letterSpacing: -0.01em
  headline-sm:
    fontFamily: Plus Jakarta Sans
    fontSize: 16px
    fontWeight: '600'
    lineHeight: 22px
  body-lg:
    fontFamily: Plus Jakarta Sans
    fontSize: 15px
    fontWeight: '400'
    lineHeight: 20px
  body-md:
    fontFamily: Plus Jakarta Sans
    fontSize: 14px
    fontWeight: '400'
    lineHeight: 20px
  body-sm:
    fontFamily: Plus Jakarta Sans
    fontSize: 12px
    fontWeight: '400'
    lineHeight: 16px
  label-md:
    fontFamily: Plus Jakarta Sans
    fontSize: 13px
    fontWeight: '600'
    lineHeight: 16px
  label-sm:
    fontFamily: Plus Jakarta Sans
    fontSize: 11px
    fontWeight: '500'
    lineHeight: 14px
  caption:
    fontFamily: Plus Jakarta Sans
    fontSize: 10px
    fontWeight: '500'
    lineHeight: 12px
rounded:
  sm: 0.125rem
  DEFAULT: 0.25rem
  md: 0.375rem
  lg: 0.5rem
  xl: 0.75rem
  full: 9999px
spacing:
  gutter: 0.75rem
  gutter-compact: 0.5rem
  margin: 1rem
  margin-panel: 0.75rem
  space-xs: 0.25rem
  space-sm: 0.5rem
  space-md: 0.75rem
  space-lg: 1rem
  space-xl: 1.5rem
---

## Brand & Style

This document describes SuperiorTeams' current dark theme and component conventions. It is not a specification of Microsoft Teams' implementation. The current values are implementation choices except where an observation is explicitly cited. A partial, authenticated Teams web runtime audit measured group-chat message typography, colors, padding, and corner radii; it did not establish the rendered font face or verify parity with Teams desktop. See `docs/design-system/teams-dark-mode-audit.md` for the evidence and limits.

The aesthetic is functional Corporate Modern: calm, utilitarian, and distraction-free. The emotional tone evokes focused productivity, clarity, and industrial precision. Visual structure relies on crisp 1px structural dividing lines and refined surface tiers rather than heavy shadows or decorative fluff, ensuring users maintain focus during long periods of deep work.

### Cross-platform rendering

- Keep Tauri's platform-default accelerated WebView compositing enabled; do not add flags that force software rendering or disable GPU compositing.
- Preserve hardware acceleration in the visible managed Teams WebView on Windows as well. The auxiliary browser's headless mode may use its headless-only low-memory flags because it has no visible surface to composite.
- Prefer solid semantic surface tokens for persistent navigation and titlebar chrome. Avoid backdrop blur, large animated shadows, filters, and permanent `will-change` layers in those regions because they expand the area that must be recomposited on every supported OS.
- Use transform and opacity for small, short-lived transitions, respect reduced motion, and profile before adding effects that retain large GPU surfaces.
- The app shell keeps a transparent native window for rounded corners. Its content paints an opaque semantic app surface, so transparency is limited to the outer shell edge.

## Colors

The palette is constructed around precise tonal differentiation across application zones to clearly separate navigation tiers, context panels, and content canvases:

- **Application background:** `#131317`
- **Main chat canvas:** `#1F1F1F`
- **Incoming message bubble:** `#292929` (`message-incoming`)
- **Incoming message text:** `#FFFFFF` (`message-incoming-text` in dark mode; matched the sampled Teams web group-chat message)
- **Outgoing message bubble:** `#2B2B40` (`message-outgoing` in dark theme; matched the sampled Teams web group-chat bubble)
- **Outgoing message links:** saturated purple (`message-outgoing-link`) distinct from the incoming-message link color.
- **Message bubble corners:** outgoing bubbles pinch the top-right corner; incoming bubbles pinch the top-left corner (`rounded-tr-sm` / `rounded-tl-sm`), as a local chat convention.
- **Title bar and navigation rail:** `#302E30` tint at 90% opacity with a short backdrop blur for visual continuity.
- **Selected conversation:** `#242424` (`chat-row-selected`); hover keeps its current background and uses the `#39393A` outline (`chat-row-hover-border`).
- **Conversation row text:** read chats use `#ADADAD` (`chat-row-read`); unread chat names and previews use white with heavier weight (`chat-row-unread`). The unread marker stays purple and sits below the timestamp.
- **Conversation list:** `#242421`
- **Chat composer:** `#292929`
- **Surface layers:** `#29292E` and `#35353B`
- **Dividers:** `#393839` for the chat list resize line; `line` is the general interactive border token (`#383842`)
- **Profile dialog surface:** `#292929` (`profile-dialog-background` in dark mode; white in light mode), neutral charcoal without the purple cast of the general elevated surface.
- **Elevated menus:** `#29292E`
- **Chat mention text:** `#9399F7` (`chat-mention` in dark mode), interactive only when the provider supplies a user identity.
- **Primary Accent (Brand Purple):** `#5B5FC7` (used for primary actions, active switches, mention badges, and key selection indicators)
- **Quoted Message Accent:** `#757575` (neutral left marker for replies that quote a previous message)
- **Reaction glyph palette:** `reaction-face`, `reaction-ink`, `reaction-tear`, and `reaction-heart` keep compact SVG reactions consistent across operating-system emoji fonts.
- **Primary Hover / Active Accent:** `#686CE0`
- **Hover Surfaces (List items, cards, interactive table rows):** `#3D3D3D`
- **Text & Foreground:** 
  - Primary text: `#FFFFFF`
  - Secondary text / metadata: `#ADADAD`
  - Disabled text / placeholders: `#707070`
- **Semantic Accents:**
  - Presence Available: `#92C353`
  - Presence Busy / DND: `#C4314B`
  - Presence Away: `#F8D22A`

## Typography

Typography prioritizes legibility and compact information density. Global interface text declares **Plus Jakarta Sans** with system fallbacks as a SuperiorTeams design choice. Chat messages use a separate system-font stack measured from the computed style of a Teams web group-chat message; the actual platform font rendered by either app remains unverified.

- **Headlines & Pane Titles:** Medium to semi-bold weights (`600`) deliver clear navigational boundaries without excessive display flair.
- **Message Content & Body:** Standard `14px` (`body-md`) with `20px` line-height. The Teams web sample computed to 14px / 20.0004px at weight 400; this chat token was aligned to that observed value.
- **Micro-labels & Badges:** `11px` (`label-sm`) and `10px` (`caption`) retain crisp legibility on dark backgrounds with elevated contrast ratios.

## Layout & Spacing

The layout is built upon a standard multi-pane desktop architecture:
1. **App Rail (Global Navigation):** 67px desktop rail (56px at compact widths), with 44px navigation cadence, 24px Fluent icons, neutral inactive glyphs, and a narrow brand-color active marker on a transparent selected surface.
2. **Left Sub-Panel (Chat / Channel List):** Resizable from 353px to 500px (default 353px), bordered on the right with a solid 1px `#39383A` separator. Keep its vertical scrolling functional while hiding the scrollbar track.
3. **Top Panel (Global Header / Title Bar):** Fixed 48px height (`#2B2B2C`), running edge-to-edge above content with a bottom 1px `#39383A` border.
4. **Main Stage (Message Canvas / Canvas View):** Fluid grid occupying all remaining space (`#1F1F1F`).

**Responsive Adaptation:**
- **Desktop (>= 1024px):** Persistent 3-tier view (App Rail + Sub-Panel + Content Stage).
- **Compact desktop (681px - 900px):** App Rail uses a 56px narrow bar; secondary list panel toggleable via overlay drawer.
- **Mobile (<= 680px):** Strict single-column stack. Bottom navigation replaces the vertical App Rail; chat view replaces list view on selection with a top navigation bar.

## Elevation & Depth

Visual separation relies primarily on tonal surfaces and 1px borders rather than floating shadows:

- **Base Tiers:** 
  - Lowest base surface: `#1F1F1F` (Central Canvas).
  - Structural navigation bases: `#2B2B2C` and `#232224`.
- **Dividers & Outlines:**
  - Crisp, structural 1px solid dividers styled with `#39383A` delineate every pane boundary, message grouping, and list item demarcation.
- **Elevated Surfaces (Modals, Popovers, Flyout Menus, Floating Toolbars):**
  - Surface fill: `#292929`.
  - Border: 1px solid `#39383A`.
  - Shadow: Highly diffused, subtle ambient shadow `0 8px 16px rgba(0, 0, 0, 0.40)` to cleanly detach floating surfaces from underlying panels without muddying contrast.

## Shapes

The design system maintains a calibrated, conservative curvature (`roundedness: 1`):
- **Base Components (Inputs, Buttons, Cards, List Item active pills):** `4px` (`0.25rem`) border radius, maintaining a precise, structured corporate feel.
- **Elevated Modals & Context Menus:** `8px` (`0.5rem`) for softened dialog frames.
- **Avatars & Presence Rings:** Fully circular (`9999px`). Message avatars use `avatar-chat` (30 px), chat list avatars use `avatar-chat-list` (34 px), and conversation headers use `avatar-chat-header` (36 px).

### Presence indicators

- All avatar statuses use one `PresenceIndicator` with fixed dimensions and bottom-right anchoring per avatar size. The ring follows the containing surface; only status fill and glyph change. Keep `offline` X and `away` clock at matched optical weight. Status labels are complete Portuguese names for tooltips and assistive technology.
- `presence-offline-badge-background` fills the Offline seal opaquely; it uses `#242421` in dark mode and the chat-list surface token in light mode so avatar photography cannot show through.
- `presence-symbol-ink` colors the clock and do-not-disturb glyphs inside yellow and red presence seals; both themes use a dark ink so the symbols remain legible without changing badge geometry.
- `presence-oof-background` is the semantic violet fill for out-of-office; availability and activity remain separate so call/available combinations are not lost.

### Chat density

- Chat uses the computed Teams web message stack `-apple-system, system-ui, Segoe UI, system-ui, Apple Color Emoji, Segoe UI Emoji, sans-serif` as a declared fallback order. This is not proof of the rendered face: the CDP platform-font query returned no face records. `text-chat-body` is 14 px / 20 px, matching the sampled Teams web message; sender (12 px/1.25), metadata (11 px/1.3), and event (11 px/1.35) tokens remain local values without runtime comparison.
- Message links retain their underline and prefer URL separators as wrap points. Mention styling applies to provider markup linked to mention metadata. Ordered and unordered lists preserve nesting, starting numbers and per-item numbers. Quoted content remains secondary and code blocks keep monospace typography.
- Individual message images are capped at 16 rem wide and 11 rem high. Consecutive images form a gallery with two columns on compact screens and four on wider screens, capped at 42 rem; thumbnails preserve their aspect ratio and open at full size on activation.
- The sampled Teams web message body uses 15 px inline padding, 6 px top padding, 8 px bottom padding, and 6 px rounded corners. SuperiorTeams now uses semantic spacing/radius tokens for these measured dimensions. Outgoing grouped messages flatten the adjacent corners based on sender grouping. Incoming bubbles retain a 2 px top-left tip at the user's request, even though the sampled Teams group-chat shape squared that joined corner. These are observations from one group-chat state; other message types may differ.
- Mention cards use the semantic `mention-card-background` token (`#242424` in dark mode; `surface-2` in light mode), independent from the general surface palette.
- Quoted-message previews use `message-quote-background` (`#242424` in dark mode; `surface-1` in light mode), separate from the message bubble surface.
- Vertical message rhythm uses distinct tokens: 2 px inside a same-sender group, 16 px between regular sender groups, 8 px between consecutive system events, and 12 px at event/message transitions. The 2 px value matches the measured gap between adjacent message bodies in one Teams web group chat. Other spacing values and the five-minute grouping cutoff remain SuperiorTeams rules without runtime confirmation.
- Authored whitespace and blank lines remain visible. HTML paragraphs receive a blank line between blocks. Reaction chips are 20 px high and overlap the bottom edge by 6 px. The chip row takes up its actual height in the virtualized row, including when the chips wrap. The chip width is independent of the bubble width.
- The conversation uses a centered reading region capped at 1024 px, with responsive 16/32 px side gutters. At desktop widths the composer occupies the same text column after the 30 px avatar track and 9 px gap; at compact widths it uses the full inset column. Messages size to content up to 84% of their row, capped at 800 px, then wrap naturally. This follows the macOS Teams captures: a long bubble measured about 772 px in the full conversation, while the narrower search-preview conversation reduced the available width. These are screenshot measurements, not computed CSS values.
- List previews retain compact 10 px labels; chat sender metadata uses its 11 px semantic token above.
- **Notification Badges & Counter Pills:** Rounded pills (`9999px`) with horizontal padding.

## Components

### Buttons
- **Primary:** Background `#5B5FC7`, text `#FFFFFF`, border `none`, radius `4px`, padding `6px 16px`, font `label-md`. 
  - *Hover State:* Background `#686CE0`.
  - *Pressed State:* Background `#4F52B2`.
- **Secondary / Ghost:** Background `transparent`, text `#FFFFFF`, border `1px solid #39383A`, radius `4px`.
  - *Hover State:* Background `#3D3D3D`.
- **Icon Action Buttons (App Rail & Message Actions):** Size `32x32px`, transparent background, radius `4px`. Hover background `#3D3D3D`.

### Chat & List Items
- **Container:** Background `transparent`, border-radius `4px`, padding `8px 12px`, margin `2px 8px`.
- **Hover State:** Background `#3D3D3D`.
- **Selected State:** Use the semantic active surface and text tokens; do not add a decorative outline unless a component specifically requires one.
- **Item Separator:** 1px solid `#39383A` dividing static sections or threads.

### Input Fields & Search Bars
- **Surface:** Background `#1F1F1F` (on `#2B2B2C` header) or `#292929` (in modals), border `1px solid #39383A`, border-radius `4px`.
- **Typography:** Text `#FFFFFF`, placeholder `#707070`.
- **Focus State:** 1px solid `#5B5FC7` outline with an inner 1px `#5B5FC7` border. No thick glow.

### Cards & Elevated Panels
- **Container:** Background `#292929`, border `1px solid #39383A`, border-radius `6px`, padding `16px`.
- **Interactive Card Hover:** Surface transitions smoothly to `#3D3D3D`.

### Checkboxes, Switches & Radio Buttons
- **Checkbox:** Square `16x16px`, border `1px solid #ADADAD`, radius `2px`, background `transparent`. Checked: Background `#5B5FC7`, border `#5B5FC7`, white checkmark.
- **Toggle Switch:** Track `38x20px`, unselected background `#39383A`. Selected background `#5B5FC7`. Thumb `14x14px` circle in `#FFFFFF`.

### Badges & Mentions
- **Mentions:** Background `rgba(91, 95, 199, 0.25)`, border `1px solid #5B5FC7`, text `#FFFFFF`, radius `4px`, padding `2px 6px`.
- **Unread Counter:** Solid pill `#5B5FC7`, text `#FFFFFF`, bold `11px`.

## Semantic theme contract

`src/styles.css` is the single color-token registry and Tailwind 4 theme entry point. Component JSX must use generated Tailwind utilities such as `bg-app-bg`, `text-muted`, `border-line`, `bg-brand`, and the feature roles listed below. Component code must not introduce raw hex, RGB, or HSL color literals, including Tailwind's built-in black/white utilities; use semantic tokens such as `text-text-on-accent`, `bg-overlay-modal`, and `bg-overlay-image`. New colors belong in both `:root[data-theme="dark"]` and `:root[data-theme="light"]`, with a semantic name. Dark is the default and the only theme currently exposed in settings, but both token sets must resolve the complete interface when selected programmatically.

The shared tokens cover app, pane, and context-menu surfaces (`app-bg`, `surface-0` through `surface-3`, `profile-dialog-background`, `chat-mention`, `chat-list`, `chat-row-selected`, `chat-row-hover-border`, `chat-row-read`, `chat-row-unread`, `chrome-panel`, `chat-menu-background`, `composer-bg`, `calendar-popover-background`), calendar event stripes (`calendar-event-busy`, `calendar-event-tentative`, `calendar-event-out-of-office`, `calendar-event-unknown`) and purple event fills (`calendar-event-busy-fill`, `calendar-event-tentative-fill`, `calendar-event-out-of-office-fill`, `calendar-event-free-fill`, `calendar-event-working-elsewhere-fill`, `calendar-event-unknown-fill`), foreground and dividers (`app-text`, `chat-event-text`, `muted`, `muted-2`, `line`, `divider`, `text-on-accent`), brand states (`brand`, `brand-hover`, `brand-pressed`, `brand-bright`, `brand-wash`, `accent-deep`, `accent-light`), messages (`chat-message-sender`, `message-incoming`, `message-incoming-text`, `message-outgoing`, `message-outgoing-text`, `message-outgoing-link`, `message-quote-accent`, `message-quote-background`), reaction glyph parts (`reaction-face`, `reaction-ink`, `reaction-tear`, `reaction-heart`), and semantic status (`good`, `warning`, `danger`).

Feature colors are also semantic Tailwind theme colors. Their roles cover titlebar controls and profile presence, navigation hover and unread indicators, calls and call-state chips, calendar today/event accents, pre-join camera/audio preview surfaces, live meeting recording/leave/share/terminal/metrics states, participant tiles, Microsoft sign-in branding, authentication errors, connection banners, overlays, and team/channel avatars. Feature-role tokens must resolve through the active theme palette; do not leave dark-only surfaces in the light theme. For the complete generated color utility names and dark/light values, see the `--color-*` aliases and paired custom properties in `src/styles.css`; do not duplicate those values in components or mock fixtures.

`ThemeProvider` wraps the React root, waits for Zustand's Tauri-backed persisted preference to hydrate, and applies `data-theme` plus the browser `color-scheme` before painting the selected theme. Zustand remains the sole preference store. The provider contract includes `dark` and `light`; dark is the first-run default and the settings UI does not expose a switch yet. Migrations preserve a valid stored preference and fall back to dark only for missing or invalid values. Both palettes define the same semantic roles, including outgoing-message foreground contrast and feature surfaces.

The semantic color registry contains more roles than the base design palette because feature states also need named colors. The examples in this document are not an exhaustive token list and do not limit the registry: every additional UI color must get a semantic role in the `@theme inline` map and a value in both theme maps, even when that role is not named elsewhere in this document. The hex/RGB values inside the two theme maps are the only allowed color literals in app source. Do not use Tailwind's built-in color names or arbitrary color values in components. `npm run check:theme` enforces palette parity, Tailwind token exposure, provider wiring, and the no-direct-color rule.

### Complete Tailwind color-token inventory

The complete inventory above is extended by the four reaction roles `reaction-face`, `reaction-ink`, `reaction-tear`, and `reaction-heart`.

The current interface uses **223 named color roles**. This registry is intentionally larger than the base palette above: feature states and branded assets need their own roles. Use these names as Tailwind color utilities (for example, `bg-app-bg`, `text-muted`, and `border-divider`). Add a role to both theme palettes and this inventory whenever the interface needs a new color.

`app-bg · surface-0 · surface-1 · surface-2 · surface-3 · profile-dialog-background · chat-mention · calendar-popover-background · calendar-overflow-background · calendar-event-busy · calendar-event-tentative · calendar-event-out-of-office · calendar-event-unknown · calendar-event-busy-fill · calendar-event-tentative-fill · calendar-event-out-of-office-fill · calendar-event-free-fill · calendar-event-working-elsewhere-fill · calendar-event-unknown-fill · chat-list · mention-card-background · chat-row-selected · chat-row-hover-border · chat-row-read · chat-row-unread · chat-message-sender · chrome-panel · chat-menu-background · chat-pinned-background · chat-pinned-border · chat-pinned-text · composer-bg · app-text · chat-event-text · muted · muted-2 · line · line-soft · brand · brand-hover · brand-pressed · brand-wash · brand-bright · startup-canvas · startup-lavender · startup-brand · startup-brand-soft · startup-ink · startup-orb · startup-orb-soft · accent-deep · message-incoming · message-incoming-text · message-outgoing · message-outgoing-text · message-outgoing-link · message-quote-accent · message-quote-background · reaction-face · reaction-ink · reaction-tear · reaction-heart · accent-light · good · warning · danger · auth-banner-bg · auth-banner-border · auth-banner-fg · auth-banner-muted · auth-banner-icon · auth-banner-button-bg · auth-banner-button-border · auth-banner-button-fg · auth-banner-button-hover · auth-banner-focus · window-controls-mac-color · window-controls-mac-box-shadow · window-controls-desktop-background · global-search-background · top-profile-background · presence-online-background · presence-busy-background · presence-dnd-background · presence-away-background · presence-offline-background · presence-offline-badge-background · presence-unknown-background · presence-oof-background · presence-symbol-ink · app-rail-material · rail-icon · rail-link-hover-background · rail-notice-background · chat-search-background · message-reaction-picker-box-shadow · message-change-dialog-backdrop-background · summary-icon-border · summary-icon-background · call-summary-border · call-card-icon-background · call-card-icon-icon-phone-color · call-card-icon-icon-phone-background · call-card-icon-icon-missed-background · call-tags-border · call-tags-background · call-tags-border-color · mini-avatars-color · week-day-head-day-today-background · day-column-today-background · month-grid-background · up-next-title-color · next-event-dot-background · next-event-footer-background · presence-text-busy-color · camera-preview-border · camera-preview-background · camera-preview-background-2 · camera-preview-background-3 · camera-preview-box-shadow · camera-preview-before-background · camera-preview-before-background-2 · camera-preview-after-background · camera-preview-after-background-2 · mock-camera-person-background · mock-camera-person-background-2 · mock-camera-person-text-shadow · mock-camera-person-color · camera-disabled-background · camera-device-badge-background · device-toggle-background · preview-hints-color · settings-card-box-shadow · audio-option-hover-border-color · prejoin-footer-color · live-meeting-bg · recording-indicator-background · recording-indicator-color · live-icon-toggle-muted-background · leave-button-color · leave-button-background · share-strip-background · shared-code-panel-background · shared-code-panel-color · terminal-panel-border · terminal-panel-background · terminal-panel-color · metrics-panel-color · metrics-panel-background · latency-card-background · chart-stroke · metric-tiles-background · speaker-card-background · meeting-chat-line-background · meeting-chat-compose-background · participant-tile-background · participant-scene-background · participant-scene-background-2 · participant-scene-background-3 · participant-scene-border · participant-scene-box-shadow · participant-1-background · participant-1-background-2 · participant-1-background-3 · participant-2-background · participant-2-background-2 · participant-2-background-3 · participant-3-background · participant-4-background · participant-4-background-2 · participant-4-background-3 · camera-glow-background · meeting-controls-border-color · meeting-controls-background · meeting-controls-color · auth-screen-background · auth-issue-border · auth-issue-color · auth-issue-background · chat-status-banner-border-bottom · chat-status-banner-color · chat-status-banner-background · message-meta-color · chat-members-backdrop-background · chat-members-dialog-box-shadow · new-chat-error-border · new-chat-error-color · new-chat-error-background · team-tree-team-hover-background · team-channel-row-hover-background · channel-message-avatar-background · channel-thread-avatar-background · divider · text-on-accent · overlay-modal · overlay-image · overlay-soft · shadow-color · good-subtle · good-border · warning-subtle · warning-border · warning-text · danger-subtle · danger-border · brand-border · avatar-violet · avatar-teal · avatar-coral · avatar-blue · avatar-amber · avatar-purple · avatar-green · avatar-slate · avatar-rose · avatar-cyan · mac-traffic-red · mac-traffic-yellow · mac-traffic-green · microsoft-red · microsoft-green · microsoft-blue · microsoft-yellow`
