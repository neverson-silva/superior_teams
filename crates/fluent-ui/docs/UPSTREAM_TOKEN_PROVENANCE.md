# Upstream Token Provenance

## Fluent snapshot

The frozen data was imported from the MIT-licensed package
[`@fluentui/tokens`](https://github.com/microsoft/fluentui/tree/6f67915833ad9ddcf03655133dd8d9c9f4806579/packages/tokens):

- Package: `@fluentui/tokens`
- Version: `1.0.0-alpha.25`
- Repository revision: `6f67915833ad9ddcf03655133dd8d9c9f4806579`
- Exported themes: `webLightTheme`, `webDarkTheme`, `teamsLightTheme`,
  `teamsDarkTheme`, `teamsHighContrastTheme`, `teamsLightV21Theme`, and
  `teamsDarkV21Theme`
- License: MIT
- Token aliases in the package: 467
- Canonical payload digest: `metadata.datasetSha256` in
  `data/upstream_snapshot.json` (computed before inserting the digest field)
- Exact file digest: `data/upstream_snapshot.json.sha256`

The complete resolved theme objects, global token groups, and typography
styles are preserved in `data/upstream_snapshot.json`. Runtime lookups use the
generated `src/generated/upstream_tokens.rs` table. Re-import with:

```sh
node crates/fluent-ui/tools/import_upstream.mjs /path/to/@fluentui/tokens crates/fluent-ui
```

Run that command from the repository root. From this crate directory, use
`node tools/import_upstream.mjs /path/to/@fluentui/tokens .` instead.

The importer rejects a package with a different name or version. The pinned
package contains both original and V21 Teams exports; the snapshot preserves
them separately. The two default reference themes are the Web Light and Web
Dark exports.

## Superior product profiles

The `Light`, `Dark`, `Classic`, and `HighContrast` profiles in this crate are
copied from the previous app theme source at
`crates/desktop/assets/theme-colors.json`. They are represented in
`src/theme.rs` as application-specific semantic mappings. Classic is a local
custom theme and is not presented as an upstream Fluent export. The mapping
preserves the source profile's central surfaces, text, brand, status, message,
conversation-selection, and meeting colors; some generic Fluent interaction
states reuse the closest existing local surface role because the old schema
did not name every state by Fluent's semantics.

## Official references

- [Fluent 2 design tokens](https://fluent2.microsoft.design/design-tokens/)
- [Fluent 2 Web color tokens](https://fluent2.microsoft.design/color-tokens)
- [Fluent UI tokens package API](https://github.com/microsoft/fluentui/blob/6f67915833ad9ddcf03655133dd8d9c9f4806579/packages/tokens/etc/tokens.api.md)

This crate has not yet completed a token-by-token upstream contract audit or
visual regression study. The pinned snapshot and generated file establish the
data source and a reproducible import path; they do not by themselves prove
that every upstream token is projected into a component.
