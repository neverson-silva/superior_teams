# Design System Architecture

## Package boundary

`fluent-ui` is an independent Cargo package and workspace. Its only runtime
dependencies are GPUI and GPUI Platform, both pinned to the same exact 0.3.0
release used by the current application. The gallery starts a desktop application
directly. The library has no path dependencies on Superior crates and reads no
files from outside this directory.

## Token flow

```text
@fluentui/tokens pinned package
             ↓ importer (development only)
 frozen JSON + generated Rust tables
             ↓ typed semantic projection
       ThemeResolver + overrides
             ↓ immutable snapshot
 foundations and GPUI components
```

The importer is pinned to package version 1.0.0-alpha.25 and its published
source revision. It writes deterministic JSON and allocation-free Rust lookup
tables. Production code does not execute Node or parse JSON. `ThemeResolver`
parses the selected upstream color literals once while it builds a
`ResolvedTheme`; components receive that copyable snapshot and do no token
parsing during render.

## Modules

- `color`: 8-bit RGBA storage, hex conversion to GPUI, and contrast math.
- `upstream`: generated lookup access for all frozen upstream theme values.
- `theme`: typed Fluent semantic colors, product-only values, theme selection,
  and typed overrides.
- `foundations`: spacing, radii, typography, motion, and GPUI elevation layers.
- `components::catalog`: generated 68-page component enum and upstream mapping.
- `components::catalog_components`: typed stateless builders for the catalog.
- `components::native`: shared GPUI visual/accessibility root.
- `components::behavior`: reusable interaction state reducers.
- `components::combobox`: keyboard-operable GPUI combobox view.
- `components::check_control`: stateful checkbox, switch, and toggle button.
- `gallery`: standalone component index, state matrix, and theme switcher.

Dependencies flow from components to the typed theme and foundations. There is
no dependency from the design system to product services, persistence, or
application view models.

## Theme profiles

The two reference profiles use upstream Web Light and Web Dark exports. Product
Light and Dark use the existing Superior palettes. Classic uses the previous
`classic_light` palette. High Contrast uses the existing dark high-contrast
palette. These product values are copied into Rust constants, and are not read
from the old application at runtime.

The resolver returns the same semantic schema for all six profiles. Product
extensions such as message surfaces, selected conversations, unread
indicators, and meeting surfaces are grouped in `ProductTokens`; they do not
replace Fluent semantic roles.

## Current scope

The catalog has shared native roots and typed entry points, but the current
code does not reproduce all 638 upstream stories or component anatomies. See
`COMPONENT_COVERAGE.md` for the per-page state and gaps. This crate does not
migrate the existing application, implement persistent theme preferences, or
claim complete accessibility and cross-platform validation. The gallery is a
developer tool, not the Superior production application.
