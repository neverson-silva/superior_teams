# gfluent-ui

Standalone Rust UI foundations and native components for GPUI. This package is
its own Cargo workspace: it does not depend on `desktop`, the app's
domain crates, asset paths, or application configuration.

The crate pins `gpui` and `gpui_platform` to `=0.3.0`, matching the version
used by the Superior application. It contains no HTML, CSS, WebView, React, or
JavaScript runtime dependencies. Node is only needed to regenerate the frozen
upstream token and Storybook inventory snapshots.

## Contents

- Frozen upstream Fluent token data for the seven exported Web/Teams themes.
- A typed semantic color schema and one-time theme resolver.
- Fluent spacing, radius, typography, motion, and elevation foundations.
- Local Light, Dark, Classic, and High Contrast product profiles copied into
  this crate from the previous Superior theme data.
- Pinned Fluent v9 Storybook inventory: 68 component pages and 638 stories.
- Shared GPUI roots and typed builders for that inventory, plus reusable
  reducers for selection, checks, inputs, overlays, toast lifecycle, carousel,
  tree, and ratings.
- A stateful `CheckControl` GPUI view for Checkbox, Switch, and ToggleButton.
- Dedicated GPUI `Combobox`/`ComboBox` view with keyboard interaction.
- A separate gallery with the component inventory and six theme profiles.

## Run the gallery

```sh
cargo run --manifest-path crates/fluent-ui/Cargo.toml --bin fluent-ui-gallery
```

From this directory, the equivalent command is:

```sh
cargo run --bin fluent-ui-gallery
```

## Use the library

```rust
use fluent_ui::{ThemeId, ThemeResolver};
use fluent_ui::components::{Button, ButtonAppearance};

let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
let save_button = Button::new("save", "Save", theme)
    .appearance(ButtonAppearance::Primary)
    .render();
```

Attach GPUI event listeners with `Button::on_click`. A disabled button omits
its listener and displays the shared disabled treatment.

The catalog wrappers are available through `fluent_ui::components`. Stateful
controls use the reducer in `components::behavior` and pass updates back into
their GPUI owner. The imported stories are a coverage index, not a claim that
each upstream sample has been implemented identically; see
[COMPONENT_COVERAGE.md](docs/COMPONENT_COVERAGE.md) for the per-page status.

## Theme model

`FluentDefaultLight` and `FluentDefaultDark` are direct projections of the
upstream `webLightTheme` and `webDarkTheme` snapshots. `Light`, `Dark`,
`Classic`, and `HighContrast` use the existing Superior product palette values
copied into this crate. The upstream Fluent package does not export a Classic
theme; Classic remains a local product profile.

See [DESIGN_SYSTEM_ARCHITECTURE.md](docs/DESIGN_SYSTEM_ARCHITECTURE.md) and
[UPSTREAM_TOKEN_PROVENANCE.md](docs/UPSTREAM_TOKEN_PROVENANCE.md) for details
and scope limitations.
