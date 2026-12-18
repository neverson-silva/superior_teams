# Token Migration Map

This map records the initial typed projection only. It is not a claim that all
427 legacy keys or all app consumers have been migrated.

| Legacy Superior key | New semantic/product field | Mapping |
| --- | --- | --- |
| `appBg` | `SemanticColors.background1` | Direct profile surface |
| `surface0` | `SemanticColors.background2`, `ProductTokens.conversation_surface` | Direct profile surface |
| `surface1` / `surface2` | Background interaction roles | Closest local surface role; review per consumer |
| `appText` | `SemanticColors.foreground1` | Direct profile foreground |
| `muted` / `muted2` | `foreground2` / `foreground3` | Direct local hierarchy |
| `line` | `stroke1` and `stroke2` | Shared legacy divider/stroke value; split intent during consumer audit |
| `brand` / `brandHover` / `brandPressed` | Brand background and states | Direct profile values |
| `brandBright` | Brand foreground and focus stroke | Direct local accent role |
| `danger` / `good` / `warning` | Status foregrounds and presence roles | Direct profile values |
| `chatItemSelectedBackground` | `ProductTokens.conversation_selected` | Direct selection surface |
| `chatItemUnreadIndicator` | `ProductTokens.unread_indicator` | Direct unread role |
| `messageIncoming` / `messageOutgoing` | Incoming/outgoing message surface | Direct message roles |
| `liveMeetingBg` | `ProductTokens.meeting_surface` | Direct meeting surface |

Fluent Default Light/Dark resolve from the upstream Web theme objects and do
not use these product mappings. Classic remains a custom local theme; no
official Fluent Classic mapping is asserted.
