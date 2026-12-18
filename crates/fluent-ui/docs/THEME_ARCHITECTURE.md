# Theme Architecture

`ThemeResolver` turns a `ThemeId` into one immutable `ResolvedTheme`. Each
profile uses the same `SemanticColors` and `ProductTokens` schema; components
do not contain theme-specific branches.

| Theme ID | Data source | Notes |
| --- | --- | --- |
| `FluentDefaultLight` | `webLightTheme` | Official upstream reference profile |
| `FluentDefaultDark` | `webDarkTheme` | Official upstream reference profile |
| `Light` | copied Superior `light` palette | Application profile |
| `Dark` | copied Superior `dark` palette | Application profile |
| `Classic` | copied Superior `classic_light` palette | Local custom profile; not official Fluent Classic |
| `HighContrast` | copied Superior `high_contrast_dark` palette | Current default contrast profile |

The other Teams light/dark, V21, and high-contrast exports remain separately
available through `fluent_ui::upstream`. They are not silently used as
application profiles.

`ThemeOverrides` provides compile-time-named optional overrides for common
semantic fields. Unknown names cannot enter the schema. Resolve a new snapshot
when theme selection or overrides change and pass the snapshot through the
view tree. No global lock or per-render resolver is used.

System appearance observation, preference persistence, custom theme
serialization, inheritance graphs, and cross-window propagation are not part
of this first standalone package slice.
