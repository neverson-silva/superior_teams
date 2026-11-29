# Internationalization architecture

## Supported locales and preference

The interface supports `pt-BR`, `es`, `en-US`, and `fr`. Operating-system and browser language tags are normalized to one of these locales, with `pt-BR` as the fallback. Users can follow the system language or select a locale manually.

The preference is read synchronously from browser storage and then hydrated from native application storage with a bounded startup budget. Updates are persisted in both stores and broadcast to other Tauri windows. Localization must never delay splash or window startup indefinitely.

## FormatJS message and formatting API

FormatJS (`react-intl`) is the single source of truth for user-facing messages. Central, typed message IDs live in `src/i18n/messages.ts`, with a complete translation for all supported locales. Do not create per-screen `*-copy.ts` catalogs or duplicate translation tables.

React components use `const { t } = useLocale()` and call `t("domain.component.message")`. The hook encapsulates the active locale, FormatJS message lookup, ICU arguments, and locale-aware date, time, number, and relative-time formatting. Components should not select the locale store just to translate or format UI text.

Messages with dynamic values use ICU arguments, plural, and select syntax. User-authored messages and Teams-provided values—names, titles, URLs, message IDs, channel IDs, and provider data—remain unchanged.

Non-React startup and error boundaries use the shared FormatJS adapters in `src/i18n`; they must not maintain independent copies of UI strings.

## Errors and external APIs

Stable application error codes map to localized user-facing messages. Preserve provider details, HTTP status, request IDs, and scopes separately for diagnostics. Locale preference is local application state; do not add locale headers, query parameters, payload fields, or auth scopes to external APIs without verified contract evidence.

## Native boundary

Locale persistence remains local to SuperiorTeams. Rust may return stable error codes and diagnostic details, but it must not duplicate interface catalogs. A localized resource found in the Microsoft Teams bundle does not prove how a service request is localized or which locale it uses.
