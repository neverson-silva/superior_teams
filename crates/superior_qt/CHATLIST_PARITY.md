# ChatList migration notes

## React dependency audit

The source tree maps the list to `ChatSectionsList.tsx`, whose row renderer is
inside `ChatScreen.tsx`. Its relevant dependencies are `ConversationAvatar.tsx`,
`Avatar.tsx`, `ProfilePhoto.tsx`, `ChatContextMenu.tsx`, `ChatSectionDialog.tsx`,
`useChatSections.ts`, `chat-sections-model.ts`, `chat-types.ts`,
`chat-avatars.ts`, `avatar-presentation.ts`, `presence-display.ts`,
`presence-follow.ts`, and the presence/auth stores. `styles.css`,
`chat-ui-styles.ts`, `TeamsFluentIcon.tsx`, `messages.ts`, and the profile-photo
helpers provide styling, icons, localization, and image behavior.

The React row has 48px minimum height, 6px vertical padding, a 1px border,
34px avatar, 14px title, 13px preview, 12px timestamp, 4px horizontal
padding, and a 10px avatar gutter. Its enclosing row adds 2px vertical padding,
so consecutive row starts are 53px apart. Section headers are
32px minimum height, uppercase 10px semibold with letter spacing, and use a
200ms chevron rotation and collapse transition. Chat row menu actions appear
on hover/focus; a right click or touch long press opens the chat context menu.
The section component also supports drag/drop ordering and section create,
rename, and delete flows. React presence badges are suppressed for groups,
meetings, and muted conversations; muted avatars receive an overlay. Meeting
and unread markers can render together.

## Parity matrix

| React behavior | Qt destination | State |
| --- | --- | --- |
| Favorites and Conversations fallback sections | `ChatList.qml` + section roles | Implemented |
| Custom sections and collapse state | QML section roles, `meusops` fixture | Collapse and chevron transitions implemented; custom CRUD parity incomplete |
| Stable conversation identity | `chatId` fixture role; `ChatList.qml` resolves selected id once | Implemented in the list; surrounding mock app still selects by title |
| Row selection, hover border, focus style | `ChatListItem.qml` | Selection and hover implemented; keyboard focus styling incomplete |
| Unread title/preview emphasis and dot | `ChatListItem.qml` | Implemented; original unread dot appears with active meeting indicator |
| Muted overlay | `ChatListItem.qml` | Implemented |
| Direct-chat presence states | `ChatListItem.qml` + `Theme.qml` | Status colors implemented; actual presence glyph/photo presentation omitted |
| Active meeting indicator | `ChatListItem.qml` | Implemented with Fluent video icon |
| Avatar photos and group member grids | `ChatListItem.qml` + Qt profile cache | Qt hydrates account and participant photos from Graph; group members are loaded on demand and the cache is account-scoped |
| Chat context menu and mute/read operations | Existing `ChatContextMenu.qml` and Main handlers | Existing mock integration retained; hover/focus entry is incomplete |
| Section create/rename/delete/move dialogs | Existing mock section handlers | Partial; React dialog interaction parity incomplete |
| Section drag/drop and ordering | `ChatList.qml` section `MouseArea` + `ListModel.move` | Custom-section movement is wired; only one custom mock section exists, so reorder cannot be exercised with current fixture. React fallback Favorites/Conversations are not draggable |
| Chat drag/drop and row drop markers | — | Not implemented |
| Resizable chat-list divider | `Main.qml` splitter handle | Implemented with 9px hit target, 280–500px bounds, 353px reset and persisted width |
| Timestamp localization/relative formatting | Fixture strings | Static mock examples only |
| Search and Chats/Unread/Meetings filters | `ChatList.qml` | Implemented using existing search/filter state |
| Virtualized/reused rows | Qt `ListView` with `reuseItems`, bounded `cacheBuffer`, and keyed incremental projection | List delegates are reused; refreshes reconcile by stable chat ID without clearing the visual model |
| Animated section collapse | Qt `NumberAnimation`, theme duration token | Collapse/expand and chevron rotation observed; 200ms OutCubic motion |

## Mock data

`ui/qml/chat/ChatListMockData.js` owns all list fixtures. It covers direct and
group chats, unread, muted, meeting, presence, empty avatar fallback, long
names, varied displayed times, mention text, drafts represented as preview
content, and the three required sections. “MeusOps” does not occur in the
audited React ChatList source; it is included as the explicitly requested local
custom section and carries no new interaction rules.

## Validation limits

Orca screenshots were captured for both running applications at the same
height and the same 353px ChatList width (Tauri window width 1512px, Qt
1440px). At the top of the list, the quick-view block, avatar/text x positions,
53px row pitch, section-header position, and timestamp right edge align closely.
The Qt panel was dragged 23px wider through its divider hit area and then
restored to 353px; the divider position and saved Qt preference both confirm
the restored width.

Qt collapse/expand was observed. Reorder was not proven: the mock has only one
custom section, while React intentionally prevents dragging its built-in
Favorites and Conversations sections. No message was sent in Tauri. `cargo check`
passes and the running Qt window reloaded the changed QML successfully.

Photo hydration is implemented in Qt. At splash synchronization, the signed-in
user photo is requested from Graph `/me/photo` with `User.Read`, participant
photos are requested by user ID, and both are persisted in the active Qt
account-scoped database. Qt no longer falls back to the legacy
`superior-teams.turso` file. The synthetic `48:notes` row points to the signed-in user's
profile cache, while group avatars use the loaded member profiles. This change
passed the Rust and QML test suites. Orca could not capture the current window
because the Mac screen is locked, so the resulting photo rendering has not been
visually confirmed after this change. No pixel-difference score is claimed.

The visual row model now reconciles inserts, removals, ordering, and changed
roles by stable `chatId`, retaining unchanged rows and delegates across refreshes.
The QML reconciliation test covers unchanged data, row updates, reordering, and
replacement without clearing the list.
