# Chat content parity audit

This document tracks the React/Tauri content contract against the Qt/QML client. The Tauri code remains unchanged and is the reference.

## React/Tauri sources inspected

- `crates/app-desktop/src/features/chat/MessageContentView.tsx`: `MessageBlock`, normalization, quoted messages, code blocks, image sizes, GIF state, shared file cards, and URL filtering.
- `crates/app-desktop/src/features/chat/MessageImageViewer.tsx`: image viewer lifecycle, keyboard navigation, close behavior, sizing, and transition behavior.
- `crates/app-desktop/src/features/chat/message-media-layout.ts`: image bounds (single: 320 × 240 logical px; gallery tile: 128 × 112; sticker: 120 × 120; loading placeholders: 224 × 126, 112 × 84, and 96 × 96).
- `crates/app-desktop/src/lib/code-highlight.ts`: highlight.js core languages (bash, csharp, css, go, java, javascript, json, python, rust, sql, typescript, xml), aliases, and token color classes.
- `crates/app-desktop/src-tauri/src/domain/message_content.rs`: persisted block and attachment contract.
- `crates/app-desktop/src-tauri/src/infrastructure/remote/graph/message_content.rs`: HTML-to-block parser, supported source tags, safe links, mentions, lists, quotes, code, image and emoji parsing, plus attachment recovery.
- `crates/app-desktop/src/features/chat/ChatScreen.tsx`: caller and message action integration.
- `crates/app-desktop/src/features/chat/chat-ui-styles.ts`: message body, author, metadata, bubble and code block metrics.

The persisted Tauri block union is `text`, `link`, `mention`, `list`, `quote`, `code`, and `image`. Attachments are separate metadata values; the domain preview classifier recognizes image/GIF, video, shared files, message references, and adaptive cards. The React content view currently renders text/link/mention/list/quote/code/image, plus shared-file cards. It does not contain an integrated PDF or general video/audio player.

## Current Qt implementation matrix

| Capability in scope | Qt implementation | Status / evidence |
|---|---|---|
| Plain text and line breaks | `chat/MessageContentView.qml` text block with wrapping | Implemented; loaded in the Qt window |
| Hyperlinks | Inline links are restricted to HTTP(S), rendered underlined, and emit a local mock notice | Partial; click callback was visible in QML, but clicking was not verified |
| Mentions | Distinct accent-colored block | Implemented visually; profile navigation is not connected |
| Ordered/unordered lists | Nested block repeater | Implemented; nested rich inline block combinations remain partial |
| Quoted/replied message | Quote card, metadata, preview and mock jump signal | Partial; target message lookup is not connected |
| Code blocks | Language label, native monospace `TextEdit`, horizontal scroll, copy, Rust syntax parser and Qt `QSyntaxHighlighter` | Implemented for the Tauri language set; scope categories map to the same semantic color tokens and adapt to the current Qt theme |
| Single image | Async `AnimatedImage`, preserve-aspect-fit, 320 × 240 cap, viewer | Partial; source recovery/authenticated Teams images are not connected |
| Consecutive image gallery | 128 × 112 gallery tiles, viewer navigation and GIF play/pause | Partial; load/error retry, exact sticker detection and React transition are not ported |
| GIF | Native `AnimatedImage` play/pause | Implemented for decodable local GIFs; offscreen animation suspension not verified |
| Shared files | Metadata card; download action changes local mock status only | Partial; no filesystem download by design |
| PDF | Native `QtQuick.Pdf` multipage viewer, page count, zoom and close | Viewer component implemented; an independent Qt smoke run loaded the fixture and reported 2 pages with no error. Dialog interaction is not yet manually verified |
| Video/audio attachment | Native `QtMultimedia` player shell and playback/seek controls | Partial; fixture has no decodable media stream, so playback is not verified |
| YouTube preview | Mock preview card with thumbnail, title, description, domain and click callback | Implemented for explicit mock `preview` metadata; callback behavior not manually verified |
| Meeting/system event | Optional `meetingEvent` model is rendered as a system activity row | Implemented for seeded fixture; parity with every Tauri event shape not verified |
| Adaptive cards/rich previews | Attachment metadata card only | Missing; no React content-view implementation was found for rendering these cards |
| Reactions and message action toolbar | Existing QML mock behavior in `Main.qml` | Functional mock actions exist; end-to-end parity has not been re-run in this pass |
| Edit/delete/forward/pin/save | Existing local QML state actions | Functional mock actions exist; rich blocks are preserved on forward only as serialized content |
| Extended formatting (bold, italic, underline, strike) | No distinct persisted block kind in the inspected Tauri union; renderer accepts plain text | Not represented in the Tauri message block contract; do not infer parity |
| Rich website/YouTube cards | No rich preview component in `MessageContentView.tsx` | Not found in the Tauri message renderer; not implemented as a new card |

## Native modules and deployment

The target machine has Qt 6.12 `QtQuick.Pdf` and `QtMultimedia` installed. `MessageContentView.qml` imports these modules directly, and `build.rs` links both Qt modules. Qt documents the multipage QML view in its [PdfMultiPageView reference](https://doc.qt.io/qt-6/qml-qtquick-pdf-pdfmultipageview.html) and the [Qt PDF licensing page](https://doc.qt.io/qt-6/qtpdf-licensing.html); deployment packaging must include this optional module and its platform plugins. Other target platforms still require a build/deployment check for the same modules.

## Native syntax highlighting

The Qt code block keeps `TextEdit` as plain source text, so selection and copy do not serialize colored markup. Rust `syntect` tokenizes the language using the precompiled grammar set from `two-face`; the selected `syntect-default-fancy` feature uses the pure-Rust regex backend. A small native `QSyntaxHighlighter` subclass applies token ranges to the `QTextDocument`. Token groups map to the same semantic app colors used by Tauri (`brandBright`, `good`, `warning`, `muted`, and inherited text color), and update when theme colors change. The Tauri npm source remains unchanged as the migration reference; `superior_qt/ui` has no JavaScript highlighter dependency.

Focused Rust checks cover token output for Rust code and grammar/alias availability for the full Tauri list: Bash, C#, CSS, Go, Java, JavaScript, JSON, Python, Rust, SQL, TypeScript, XML/HTML and the aliases `sh`, `shell`, `py`, `ts`, `js`, and `cs`.

## Validation completed in this change

- `cargo test syntax_highlighting::tests` passed: Rust token ranges include keyword/string styles, and all Tauri languages and aliases resolve to bundled grammars.
- `cargo build` passed for `superior_qt/ui`, including the Qt PDF/Multimedia modules and the Rust syntax engine/C++ highlighter bridge.
- A fresh `cargo run` currently stops at the existing unresolved `ChatProfileHoverCard` type in `qml/chat/ChatList.qml:341`; the full window could not be used for a new visual comparison during this change.
- An Orca screenshot of the live desktop confirmed the chat still lays incoming messages on the left and outgoing messages on the right.
- Captured Qt after-state: `superior_qt/docs/evidence/chat-content-qt.png` (same window size as the visible Tauri window, but the message fixture and conversation state were not equivalent).
- The earlier live visual inspection and screenshot used the pre-highlighter Qt state; they do not validate the new token colors and did not provide a matched Tauri/Qt screenshot pair or pixel diff.
- PDF fixture loading was verified with the local `qml` runner (`PdfDocument.status == Ready`, 2 pages, no error). PDF page navigation, dialog zoom controls, link click, viewer keyboard navigation, GIF pause, and message action callbacks have not yet been exercised manually in this pass.

## Remaining work before parity can be claimed

1. Compare the Qt token segmentation and colors against the Tauri `highlight.js` output for representative snippets in every supported language; the Qt renderer now uses `syntect`/`two-face` and native `QSyntaxHighlighter`, with equivalent semantic token colors rather than the JavaScript library.
2. Connect authenticated Teams/hosted message-image sources and their retry/loading states.
3. Reproduce the React image viewer transition/focus behavior and verify gallery navigation and Escape in the running window.
4. Map every attachment shape used by Tauri and test PDF/video/file actions, including loading and unavailable states.
5. Compare the same seeded conversation in Tauri and Qt at matching window size, scroll offset and theme, and retain before/after captures plus per-component measurements.
6. Verify all Qt module packaging on macOS, Windows and Linux.
