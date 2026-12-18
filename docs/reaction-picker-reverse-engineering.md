# Teams reaction picker reverse engineering

## Scope and confidence

This note separates observations of the running Teams client and its shipped bundle from source patterns in the adjacent `rusty-teams-main` and `better-teams` repositories. Those repositories are comparison material, not proof of Microsoft Teams behavior. No message reaction was sent during this inspection.

## Running Teams UI — observed

REA observed the already-running Microsoft Teams macOS window after the user opened the picker (Evidence `ev_8713d5afdf6cc65638c2938f4f606d6535722cf2c03c97438d43bc30f4894814`). The picker exposes:

- Search field: “Pesquisar emojis, GIFs ou adesivos”.
- Current section: “Recentes”, with 48 menu items, each exposed as an image.
- Category tabs: Recentes, Smileys, Gestos de mão, Pessoas, Animais, Comida, Viagem e lugares, Objetos, Atividades, Símbolos, and “O emoji da sua organização”.
- The accessibility tree reports the recent list and tabs, but not the implementation of their network requests, source asset URLs, animation variants, or update protocol.

The user then selected “O emoji da sua organização”. A second REA capture confirmed that this is a separate, populated organization catalog with 59 image/menu items and an “Adicionar emoji” control (Evidence `ev_2c468802b84b86179047c002431c0a018e0372544ea0b0aa0bacc73c33aa8782`). Item labels and organization-specific content are intentionally not recorded here. In the same accessibility capture, the standard catalog exposed 219 Smileys, 63 Gestos de mão, and 247 Símbolos entries; other category panes were present but did not expose their item children in that capture. The tree does not reveal whether these lists were fetched on opening, preloaded, or read from a cache.

The user's screenshot independently shows a compact popover anchored above the message controls, search at the top, a recent emoji grid, and a category strip at the bottom. The current REA observation confirms the search and category labels. It does not establish interaction behavior for selecting, toggling, or loading a category.

## Shipped macOS app — observed limits

REA inspected the supplied `Microsoft Teams.app` bundle and its asset catalog (Evidence `ev_92b03b0cd093b12a0dc4cdbc9d79058149a91e0578d6e6b46f78232b2612723` and `ev_26b9f39cd8fb1458d649f884570b92980d6853db1f281faa104b81cb35a54935`). The scanned bundle contained native app/framework resources and client bridge bundles, but no paths named for reaction, emoji, sticker, or GIF assets. The main `Assets.car` entries examined were app icon resources and a calendar image; no reaction catalog was identified. This is not proof that the running web application has no bundled or remotely loaded assets: the scan does not follow 35 symlinks, does not inspect the live app's WebView source, and does not extract rendition bytes.

The app's primary chat UI runs in an embedded WebView. The reaction picker/catalog is therefore not explained by the native executable or the examined native asset catalog. The REA inspection does **not** identify the picker asset CDN/provider or the API that supplies organization emoji.

An authorized passive inspection of the Teams web page observed image resources, including page-local blob URLs and profile images, but captured no reaction picker session or reaction asset traffic (Evidence `ev_2088aa8e84ff4162a77ef10090623bf32fb6a93c5e7dcac10f587cf15dd59e3a`). These observations are from Teams web in a browser, not a controlled native-app picker network trace.

## SuperiorTeams implementation — source observed

- `src/components/MessageReactions.tsx` now renders standard emoji using static Teams emoticon images from the v2 public CDN. Images are lazy-loaded and kept inside fixed-size viewports; if the CDN asset fails, the corresponding Unicode glyph remains as a fallback.
- The picker has a localized search field, recent items persisted as a bounded list of at most 48 glyphs, standard category tabs, a grid, close-on-outside/Escape behavior, and an organization tab. The organization tab shows an honest unavailable state: this app has no observed organization-emoji listing contract. This does not reproduce the 59 tenant-only emoji seen in the original account.
- The standard tab labels and glyph-to-asset metadata are source-inferred from [`rusty-teams-main/crates/app/assets/emoticons.tsv`](../rusty-teams-main/crates/app/assets/emoticons.tsv), [`crates/app-base/src/emoticons/mod.rs`](../rusty-teams-main/crates/app-base/src/emoticons/mod.rs), and [`scripts/teams-emotions.py`](../rusty-teams-main/scripts/teams-emotions.py). The glyph categories in the implementation are a curated local subset; exact category membership and exact catalog parity with the running Teams version have not been established.
- The same Teams asset component renders the reaction pills and the quick reactions. Existing hosted/custom reaction images still use the message-media adapter. An unavailable hosted custom reaction now falls back to its label instead of an invented sparkle emoji.
- `src/features/chat/reaction-state.ts` preserves the first-seen group order and pending local reactions. `ChatScreen.tsx` applies the local intent before awaiting the remote operation. This task should leave those ordering, optimism, and synchronization paths intact.
- The Graph adapter sends the existing `reactionType` through `setReaction`/`unsetReaction`; reaction group rendering normalizes provider aliases to Unicode in the Rust domain layer. This protocol is independent of the picker presentation.

The source-derived asset URL is `GET https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/{id}/default/100_f.png`. The checked-in Rusty Teams `EmoticonTag` uses the static `{size}_f.png` rendition; the same resolver has a separate `100_anim_f{tone}.png?v={etag}` animated-strip route. The CDN GET is anonymous and uses no tenant token. The route and asset metadata are **source-inferred, runtime-unverified** for this app; the original Teams session's network request was not captured.

## Comparison repositories — source inferred only

- Rusty Teams uses a local `emoji.tsv`, a recent-use store, category/grid UI, and its own fallback recent set. Those are Rusty Teams choices, not verified Teams assets or catalog semantics.
- Better Teams uses a curated Unicode catalog with four categories and local recents. It also documents a failed attempt to use the macOS character palette because it cannot reliably return a pick to the app. Its catalog and UX are not the Microsoft Teams catalog.

## Current conclusion and unresolved work

Verified: the installed Teams UI has a searchable picker with 48 recent items, ten standard emoji categories, and a separate organization emoji category populated with 59 organization-specific images in the observed account. SuperiorTeams now has a searchable categorized picker and uses source-inferred Teams CDN assets for standard emoji. The local category list is a curated subset, and organization emoji are not populated.

Not verified: whether the original running picker uses the same CDN sprite endpoint as Rusty Teams; how organization-specific emoji are fetched and paginated; complete category membership; and behavior for reaction removal/reinsertion across two participants. The implementation does not query a guessed private endpoint or claim full catalog/tenant parity.

The CUA request to control Microsoft Teams was rejected by automatic review (“Computer Use was not approved to use Microsoft Teams”). REA passive observation was allowed and used. Because the picker was already open, its structure was recorded without further input. To complete asset-origin and interaction tracing, the original app needs to be available for an authorized REA network/runtime capture while the picker is opened and categories are selected; no control-review bypass was attempted.
