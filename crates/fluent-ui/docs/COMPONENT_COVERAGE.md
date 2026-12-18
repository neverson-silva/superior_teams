# Component Coverage

## Inventory source

The source baseline is Microsoft's Fluent UI React repository at revision
`ec1e636931db09cf6e2138af77e8f6835ce9bc2e` (`@fluentui/react-components`
`9.75.3`). Its Storybook inventory has 68 docs entries and 638 stories.
`data/storybook_catalog.json` contains the full imported story list;
`ComponentKind::behavior_profiles()` maps every imported entry to the reusable
state reducers that fit its primary interactions.

The source-level API inventory is broader: `data/react_component_api_catalog.json`
records 199 public component implementations re-exported by
`@fluentui/react-components` at that revision, including composable parts that
do not have their own Storybook page. This coverage document's table is still
organized by the 68 docs entries; it does not yet claim a native type and full
behavior port for each of the 199 exports.

`src/public_api_contract.rs` compile-checks all 199 export names against the
crate's public `components` module. That verifies names and Rust exports only;
it does not count as React behavior parity. The behavior gaps below remain the
implementation checklist.

Two docs entries are infrastructure helpers rather than visible controls:
`Portal/Portal` and `Portal/toMountNodeProps`. Calendar, DatePicker, and
TimePicker live in separately published React compatibility packages and do
not appear among the 199 umbrella-package exports or the 68 Storybook pages.
They are included in the native desktop scope and tracked separately below.

The full React package/source/test mapping at that pinned revision is in
[UPSTREAM_REACT_AUDIT.md](UPSTREAM_REACT_AUDIT.md), with interaction-level
source paths in [REACT_SOURCE_REVIEW.md](REACT_SOURCE_REVIEW.md). The React
checkout is used only for research and is not a dependency of this crate.

## What is implemented

- Visible controls now have component-specific views or constructor APIs;
  `components::catalog_components` remains as an empty compatibility module.
  Shared theme, behavior, and layout helpers are implementation details rather
  than substitute component surfaces.
- `Button` now exposes Fluent's secondary default, appearance, size, shape,
  optional icon placement, disabled-focusable policy, and pointer/focus states.
- `CompoundButton`, `MenuButton`, and `SplitButton` render their own button
  anatomy. Menu and split buttons include disabled menu items, selection,
  keyboard movement, Escape/Tab dismissal, and click-outside dismissal.
- Display controls now include Badge color/appearance/shape/size variants,
  CounterBadge zero/dot/max rules, status-specific PresenceBadge symbols,
  label markers, typography variants, image fit/loading/error slots, horizontal
  and vertical Dividers, determinate/indeterminate ProgressBar, Spinner, and
  Skeleton shapes/text lines.
- Identity/composition views now include Avatar name-derived initials,
  supported sizes, named/hash colors, image and presence slots, active styling,
  AvatarGroup spread/stack/pie layouts and overflow list, Persona text/status
  composition, and Card appearance/orientation/selection plus header/footer/
  preview building blocks.
- RadioGroup, TabList, Rating, and RatingDisplay have dedicated native
  anatomy and their primary controlled/uncontrolled, keyboard, and display
  behavior.
- Link and Breadcrumb have dedicated navigation semantics, a collapsed-item
  menu, focus modes, and callbacks for host navigation.
- Field composes a labeled control with required marker, hint, orientation,
  size, and validation message. MessageBar has intent, shape, layout, and a
  dismiss action.
- Dialog and Drawer have their own open state, trigger, content, dismissal,
  modal/layout variants, and action or placement APIs. Popover, Tooltip, and
  InfoLabel have dedicated anchored surfaces and trigger behavior. `InfoButton`
  is a standalone stateful button with text or rich view content, controlled or
  default-open state, size-derived popover defaults, placement/appearance/arrow
  options, focus transfer and restoration, and Escape/outside/focus-out closing.
- Tag, InteractionTag, and TagGroup have dedicated appearance/shape/size,
  selection, and dismissal behavior.
- TagPicker has removable/focusable chips, grouped/filterable options,
  controlled selection/open state, callbacks, noPopover mode, and keyboard,
  cursor, and clipboard handling.
- Carousel and CarouselNav provide grouped pages, circular movement, alignment,
  appearance, selectable tab-style dots, and optional mouse-drag navigation.
- ColorPicker composes an HSV plane with pointer/keyboard area changes, hue,
  saturation, brightness, and alpha sliders; SwatchPicker defaults to the
  upstream row/radiogroup mode and supports grid cells, controlled selection,
  disabled swatches, source sizing/shapes, Arrow-mode focus transfer without
  changing selection, and the per-swatch Tab stops used by Tab mode.
- Menu and MenuList have grouped action, checkbox, and radio items with
  keyboard movement, disabled-item handling, open state, and dismissal rules.
- List provides single/multiple selection and orientation-aware movement;
  Toolbar has its own action controls and roving keyboard focus.
- Nav supports nested links, expandable sections, selected routes, collapsed
  presentation, and tree-style keyboard movement.
- DataGrid and Table render their own row/column anatomy, sorting, row
  selection, and keyboard navigation; DataGrid cells retain individual GPUI
  focus handles and transfer focus for arrow, Home/End, and page navigation.
  Table-family parts (`TableCell`, `DataGridCell`, header/body/row/selection
  cells, layout/actions, and resize handle) are also public builders. Tree supports nested branches, checked
  selection, expansion, and typeahead. Overflow packs by priority and exposes
  the hidden actions in its own menu.
- Input, SearchBox, Textarea, Select, Slider, and SpinButton have component
  specific value models and keyboard/pointer behavior. Toast and Toaster now
  support lifecycle callbacks, priority queueing, limits, updates, positioning,
  and actions. PortalHost provides an app-mounted overlay layer.
- `Combobox` is a dedicated GPUI view with GPUI's native text-input/IME bridge,
  UTF-16 selection mapping, marked-text underlining, caret and range painting,
  pointer cursor placement, and drag selection. Its model supports controlled and
  uncontrolled values, selected options and open state, filtering, freeform
  and multiple selection, grouped options, keyboard-reachable disabled
  options, arrows, Home/End, PageUp/PageDown, Enter, Space, Tab commit, Escape,
  backspace, outside dismissal, select-only Dropdown mode, and configurable
  initial value/open state. The faceplate supports cursor/range editing,
  clipboard shortcuts, clear-selection visibility, exact-match blur commit,
  React's distinct closed/open typing, Space, Enter, and Alt+ArrowUp rules, and
  active-descendant suppression while moving the text cursor horizontally.
  `Field::configure` explicitly transfers the Field label, required
  state, size, and validation/help description before the control is mounted;
  error/warning/success states also color the faceplate border. GPUI 0.3 still
  lacks `aria-invalid`, `aria-required`, and `aria-hidden` setters, while full
  arbitrary React slots and implicit shared-context composition remain open.
- `CheckControl` provides a stateful GPUI view for Checkbox, Switch, and
  ToggleButton, with mixed/checked states, keyboard activation, disabled and
  read-only policies.
- `Accordion` renders native heading/button/panel anatomy and supports disabled
  items, single or multiple open panels, collapsible rules, default open values,
  and optional linear/circular keyboard navigation.
- Calendar, DatePicker, and TimePicker now use dedicated native surfaces
  grounded in the React compatibility packages. Calendar owns date ranges,
  bounds, localized labels, month/year navigation and roving date focus;
  DatePicker composes Input and Calendar with parsing, validation and open
  state; TimePicker generates a bounded option range and uses Combobox for
  selection, freeform parsing, and its keyboard contract.
- Shared state reducers cover roving selection, check state, text entry,
  combo-box selection, numeric input, disclosure, overlays, toast lifecycle,
  carousel movement, tree navigation, and rating.
- The native gallery can select all 68 entries and switch among six theme
  profiles. Each visible sample is component-specific; infrastructure entries
  are identified as helpers rather than rendered as generic controls.

## Coverage status by upstream page

Dedicated component-specific native anatomy or constructor APIs are available
for the visible Fluent UI entries, including DataGrid, Table, Tree, Overflow,
Toast/Toaster, Input, Textarea, SearchBox, Select, Slider, SpinButton,
TeachingPopover, and PortalHost. The coverage table lists the behavior that is
ported and the remaining differences against the pinned React source.

“Indexed stories” means their names and metadata are frozen in the catalog. It
does not mean every upstream story has a matching native implementation.
Rows identify the component-specific anatomy and behavior that is ported.
Story-specific slots and interactions remain open unless the status describes
them as ported. The 638 upstream stories are not replicated one-for-one.

| Upstream page | Stories indexed | Shared behavior reducer | Status |
| --- | ---: | --- | --- |
| Accordion | 13 | Disclosure | Native header/button and panel parts plus open rules; a sole open header in noncollapsible mode stays focusable but cannot activate; opt-in linear/circular arrow navigation now moves actual focus among enabled headers; collapse motion and shared-context composition remain open, and focus behavior still needs runtime verification |
| Avatar | 14 | Stateless | Native image role, name-derived initials, default/custom icon fallback when initials are empty, image layering, sizes, shape, all color modes, active/presence states and React-shaped accessible name composition with explicit override; exact active ring masking and inactive scale animation remain open |
| AvatarGroup | 7 | Stateless | Native spread/stack/pie layouts and source partition rules; integrated overflow focuses its surface on open, exposes expanded state and an open-change callback, and closes on Escape, outside click or focus leaving trigger/surface. Counts clamp to `99+`. Standalone `AvatarGroupPopover` follows the source's 16–128 px sizes, default icon threshold below 24 px, `+N`/`99+` labels, pie-layout empty trigger, tooltip-derived accessible name and 220 px scroll surface with dialog/list semantics. Its `into_popover` view adds controlled/uncontrolled state, surface focus, focus-out/Escape restoration and trap-focus behavior through GPUI Popover; plain `render` remains a stateless builder. Rendered hover tooltip, implicit AvatarGroup context and arbitrary React slots remain open |
| Badge/Badge | 7 | Stateless | Native six source-sized variants and default circular shape, filled/outline/ghost/tint and Fluent color tokens, optional text/rich-view icon before or after the label |
| Badge/Counter Badge | 6 | Stateless | Native dot, max display, show-zero and color rules |
| Badge/PresenceBadge | 4 | Stateless | Six Fluent sizes, status/out-of-office-specific filled or regular SVG glyphs, background and status palette tokens, image role, overrideable accessible label, and React's status plus out-of-office label combinations; exact upstream icon paths remain open |
| Breadcrumb | 4 | Selection | Dedicated hierarchy, BreadcrumbButton and divider parts, collapsed-item menu, click navigation callback, tab/arrow focus modes and viewport-aware anchored overflow menu; responsive measurement and focus-trapped popover remain open |
| Button/Button | 8 | Action | Native secondary default, appearances, sizes, shapes, icon placement, hover/pressed/focus-visible and disabled-focusable policy |
| Button/CompoundButton | 7 | Action | Native primary/secondary content, icon placement, appearance/size and disabled focus policy |
| Button/MenuButton | 10 | Action, overlay, selection | Native trigger/menu with controlled/default open state and callbacks, initial menu focus, trigger restoration on Escape/action, disabled-item movement, Enter/Space, Home/End, Escape/Tab, outside dismissal, timed typeahead and viewport-aware anchored placement; appearance/size/shape, text or rich-view leading/trailing icon and custom menu-icon builders; arbitrary React slot overrides remain open |
| Button/SplitButton | 10 | Action, overlay, selection | Separate primary action and labeled menu trigger; controlled/default open state and callbacks, menu focus, disabled-item movement, Enter/Space, arrows, Home/End, Escape/Tab, outside dismissal, focus restoration, timed typeahead and viewport-aware anchored placement; appearance/size/shape, text or rich-view primary icon with before/after placement, and custom menu-icon builders; arbitrary React slot overrides remain open |
| Button/ToggleButton | 9 | Check | Dedicated pressed/unpressed role, controlled/uncontrolled state, keyboard activation, disabled-focusable focus without state changes, change callback, `isAccessible` selected treatment, icon placement, five appearances, three shapes and three sizes; forced-colors and filled/regular icon slot swapping remain open |
| Calendar | 0 | Date selection | Native controlled/uncontrolled date selection, day/week/work-week/month ranges, min/max/restricted dates, week rules, month/year views, day arrows/Home/End/PageUp/PageDown/Ctrl navigation, 4×3 month/year grid arrows with roving focus and disabled-item skipping, Enter/Space activation, focus restoration, localized strings and go-to-today; responsive picker layout and all React slot/context behavior remain open |
| CalendarDay | 0 | Date selection | Exported month panel with localized month header, bounded previous/next month callbacks, optional header and close actions, and composed date grid; bounds, restricted dates, day/week/work-week/month selection ranges, week numbers and Enter/Space activation are supported. Direct arrow-key focus transfer in this stateless panel builder, exact React motion and date-formatting injection remain open |
| CalendarDayGrid | 0 | Date layout | Native weekday headers, 5/6-week rows, out-of-month dates, week numbers and first-week rules; `into_view` provides roving tab focus, Left/Right/Up/Down transfer, RTL-safe horizontal movement, restricted-date skipping with reverse fallback, and React's boundary `onNavigateDate` behavior. Controlled date selection emits bounded/restricted day, week, work-week or month ranges; static `render()` remains layout-only. Hover-range styling, marked-day callbacks and motion remain open |
| CalendarMonth | 0 | Date selection | Native twelve-month grid, year header and bounded previous/next-year callbacks; month activation reports the navigated date, respects date bounds, and exposes optional current/selected highlights and header callback. `into_view` adds 4×3 roving arrow/Home/End focus, disabled-month skipping, Enter/Space activation and controlled `set_navigated_date`; static `render()` remains layout-only. Exact motion and injected date formatting remain open |
| CalendarYear | 0 | Date selection | Native twelve-year grid with bounds, current/selected highlights and accessible grid semantics; year activation reports `onSelectYear`, range arrows update the local twelve-year range and report its start, and the header callback is exposed. `into_view` adds 4×3 roving arrow/Home/End focus, disabled-year skipping, Enter/Space activation and controlled `set_from_year`; static `render()` remains layout-only. Exact motion remains open |
| Card/Card | 10 | Stateless | Native filled/alternative/outline/subtle surfaces with elevation, vertical/horizontal layout, controlled/uncontrolled selection, disabled state, keyboard-focusable hidden checkbox with Space toggling and focus ring, checkbox and floating-action slots, and GPUI focus-group behavior for Enter-to-enter, Escape-to-exit, Tab trapping, Tab exit at group boundaries, and direct tab traversal; selection actions are suppressed while focus is within a descendant control, while exact event-target filtering, custom checkbox/action wiring, checkbox label/context wiring, and arbitrary React slot props remain open |
| Card/CardFooter | 1 | Stateless | Native content/action alignment |
| Card/CardHeader | 1 | Stateless | Native image, header, description and action slots |
| Card/CardPreview | 1 | Stateless | Native media preview and logo slot; selectable-card accessible name discovery remains open |
| Carousel/Carousel | 10 | Carousel, selection | Dedicated region with grouped slides, active page, circular movement, alignment, flat/elevated surfaces and previous/next controls; focus transfers to the opposite navigation control when an endpoint button becomes unavailable; opt-in interval autoplay resets on manual page changes and pauses while hovered or keyboard focus is inside; `draggable(true)` continuously offsets the visible page during mouse drag and changes pages after an 18%-of-viewport or 48 px threshold; page changes support GPUI `Slide` or `Fade` transitions with reduced-motion support, and the detailed callback reports click/drag/autoplay source. Dedicated slide/card/viewport/button parts are exposed. Continuous track rendering of neighboring pages, touch gestures, Embla's spring physics/duration semantics, whitespace containment, RTL direction and live announcements remain open; GPUI 0.3 has no `aria-disabled` setter for unavailable buttons |
| Carousel/CarouselNav | 1 | Selection | Dedicated tab-list and page tabs with active state, accessible labels, click callback and brand/elevated color treatment; selected tab is the initial tab stop, and Left/Right move focus among tabs without changing selection, matching React's horizontal arrow-navigation group |
| Checkbox | 9 | Check | Dedicated checkbox role, checked/mixed marks, controlled/uncontrolled value, Space activation, disabled/read-only behavior, change callback, square/circular shape, medium/large size, label before/after and required marker; `Field::configure` propagates label, required/invalid state, size and validation/help description; native input and ARIA validity semantics remain open |
| ColorPicker | 8 | Selection | Integrated HSV picker with controlled/uncontrolled changes, hue/saturation/brightness area, pointer drag and two-axis keyboard sliders, hue/saturation/value rails, alpha checker track and keyboard/pointer changes, color preview/hex summary, and shape propagation; editable color text, full React context/provider composition and input-slot parity remain open |
| Combobox | 17 | TextInput, ComboBox, selection | Native faceplate/listbox, selectable Option rows, groups, controlled/default value, selected options and open state, disabled-option navigation, filtering/freeform/multiselect, keyboard edit cursor/ranges and clipboard, GPUI native text-input/IME bridge, UTF-16 ranges, marked-text underlining, caret/range painting and pointer selection, clearable single selection, `onOptionSelect` payloads, previous/next active-option callbacks, keyboard-focusable expand trigger, focus transfer between trigger parts, exact collapsed-input blur commit, outside dismissal, React keyboard rules, viewport-aware anchored listbox with configurable side, top/bottom alignment and inline rendering, and post-mount option replacement that preserves query/selection and rehomes active focus; explicit `Field::configure` propagates label, required state, size and validation/help description; GPUI 0.3 lacks invalid/required/hidden accessibility setters, left/right cross-axis alignment and portal mounting, and arbitrary React slot/context parity remains open |
| DataGrid | 17 | Table, selection | Dedicated grid and row/cell semantics, sortable columns, controlled/uncontrolled row selection, disabled rows, arrow/Home/End/Page navigation, individual header/cell focus transfer, and opt-in resize handles with min/max width callbacks; reorder, virtualization, and React context/slot parity remain open |
| DatePicker | 0 | Date input, overlay | Native Input + Calendar composition with controlled/default date and open state, format/parse closures, required/invalid/out-of-bounds results, bounds, open-on-click/focus, Enter/ArrowDown/Escape, Calendar focus, click-outside dismissal and viewport-aware anchored positioning; browser `Date.parse` locale parity, native portal mounting, scroll-outside dismissal, modal focus trap, and ARIA modal/form wiring remain open |
| Dialog | 18 | Overlay | Dedicated modal/non-modal/alert surfaces, controlled or uncontrolled open state, trigger, Escape/backdrop policy, surface/body/title/content/actions parts, modal Tab wrapping across rendered controls, initial focus and trigger-focus restore; viewport portal, motion, arbitrary slotted descendants, and shared-context composition remain open |
| Divider | 6 | Stateless | Native horizontal/vertical, inset, content and appearance variants; GPUI 0.3 has no exposed separator role |
| Drawer | 20 | Overlay | Dedicated left/right/bottom positions, four sizes, modal/backdrop policy, Escape/close behavior, header/body/footer plus inline/overlay presentation parts, initial focus, modal Tab wrapping and trigger-focus restore; viewport portal, motion, arbitrary slotted descendants, and shared-context composition remain open |
| Dropdown | 14 | ComboBox, selection | Select-only mode uses the native faceplate/listbox and timed typeahead; its clearable single selection has a separately focusable `Clear selection` button that returns focus to the trigger, plus keyboard-focusable expand behavior and exact collapsed-input blur handling; complete slot/API parity remains open |
| Field | 10 | Stateless | Dedicated label/control/hint/validation composition, orientation, required state and size; `Field::configure` transfers context into Combobox/Dropdown, RadioGroup, Checkbox, Switch, Input, SearchBox, Textarea, Slider and SpinButton before mounting; GPUI cannot expose label-for, `aria-invalid` or `aria-required` relationships |
| FluentProvider | 5 | Stateless | Dedicated explicit theme boundary resolving theme IDs and applying background/text tokens to a standalone subtree; React context injection and runtime direction/localization providers remain open |
| Image | 7 | Stateless | Native dimensions and block sizing, square/rounded/circular shape, border, shadow, default/none/center/contain/cover fit plus native fill/scale-down extensions, loading/fallback slots and alt-text image role; React style slot overrides and host asset loading remain open |
| InfoLabel | 4 | Overlay | Dedicated required/disabled/sized label, optional InfoButton trigger (omitted for empty info), string or rich-view note content, above-start arrow popover, keyboard activation, focus transfer to the note surface, Escape/click-outside/focus-out dismissal; label-for wiring remains open. Standalone `InfoButton` also supports rich content, controlled/default open state, size-derived popup styles, custom placement/appearance/size, arrow control, and focus-aware dismissal; React's separate portal mode, all root/info/popover slot props and full icon variants remain open |
| Input | 10 | TextInput | Dedicated single-line editor with text/email/number/password/search/telephone/URL modes, controlled/uncontrolled value, native GPUI text input and IME composition, UTF-16 platform ranges mapped to UTF-8 storage, marked-text underlining, painted caret/selection with horizontal caret-follow scrolling, pointer selection, grapheme-aware deletion, copy/cut/paste, prefix/suffix, validation, required/disabled/read-only, UTF-16 length limit and submit callback; explicit `Field::configure` propagates label, required, size, validation and help text; arbitrary React slots remain open |
| Label | 5 | Stateless | Native disabled and required marker styling; GPUI has no exposed label-for relationship |
| Link | 7 | Action | Dedicated link/button semantics, default/subtle appearance, inline, disabled and disabled-focusable; URL is exposed for host navigation callbacks |
| List | 11 | Selection | Dedicated list/listbox anatomy, source-compatible nonselectable default, single/multiple selection, descriptions, density, disabled items, orientation-aware arrows and Home/End, and active-descendant announcements while the selection list owns focus; virtualization, rich list-item slots, and full context-driven ListItem composition remain open |
| Menu/Menu | 29 | Overlay, selection | Dedicated trigger/popover/group/divider/split-group and action/checkbox/radio/link/switch item parts; root supports click/hover opening, arrows/Home/End/Enter/Space/Escape/Tab, outside dismissal, timed typeahead, initial active-item focus, trigger-focus restore on Escape/action and viewport-aware anchored placement; nested submenu placement and shared-context composition remain open |
| Menu/MenuList | 6 | Selection | Dedicated menu/list item roles, icons, secondary text, groups, action/checkbox/radio selection, keyboard movement and timed typeahead; submenu context and full disabled focus policy remain open |
| MessageBar | 9 | Overlay | Dedicated info/success/warning/error, title/body/actions/group parts, square/rounded, single/multiline and dismiss behavior; automatic reflow and motion remain open |
| Nav | 5 | Selection | Dedicated nested links, AppItem/AppItemStatic, categories, subitems, split destination/disclosure, drawer header/body/footer and hamburger parts; root supports selected routes, collapsed presentation, tree-style keyboard movement with actual focus transfer, and link-specific Enter activation; responsive behavior and current-page announcements remain open |
| Overflow | 14 | Action, layout | Priority packing uses upstream priority and tie-order rules, pinned items, horizontal/vertical axes, direction, padding and minimum-visible options; grouped visibility states, `OverflowDivider`, and a renderless reorder observer are supported, with a keyboard menu for hidden actions and viewport-aware anchored placement. Intrinsic size measurement, resize observation and React child-registration/context/slot behavior remain open |
| Persona | 6 | Stateless | Native six sizes, avatar or presence-only composition, text position/alignment, and four text lines |
| Popover | 14 | Overlay | Dedicated controlled/uncontrolled open, click/hover trigger, Enter/Space activation, automatic surface focus, Escape focus restoration, source-default group semantics, placement, size/appearance, arrow, rich or bare custom trigger/surface view builders, configurable trigger label and surface role/name, and PopoverSurface/PopoverTrigger parts; `trap_focus` closes only after focus has entered and then left the trigger/surface; `close_on_scroll` handles scroll events delivered through the GPUI view tree and ignores scrolls inside the trigger/surface; outside dismissal and viewport-aware anchored placement are supported, and arrow direction follows the measured placement after a flip. Native portal, document-wide outside-scroll observation, hover-leave delay, and full React slot/context composition remain open |
| Portal/Portal | 1 | Overlay | Dedicated GPUI `PortalHost` root with independently mounted content builders, top/center/bottom placement, transparent/backdrop/dimmed surfaces, Escape/outside dismissal and mount/unmount APIs; true native window portal, focus trap/restore and mount-node interoperability remain open |
| Portal/toMountNodeProps | 1 | Catalog helper | Not a visible component |
| ProgressBar | 7 | Stateless | Native value/max clamping, determinate-only ARIA values, medium/large thickness, rounded/square shape, brand/success/warning/error Fluent colors, Field label/description/validation propagation, mutable value/max/color setters, 3-second indeterminate slide and reduced-motion opacity pulse; disabling indeterminate motion leaves a static 33% bar. GPUI does not expose React's `aria-labelledby`/`aria-describedby` ID relations, arbitrary root/bar DOM slot props, or a custom MotionSlot renderer |
| RadioGroup | 9 | Selection | Dedicated radio item anatomy, descriptions, required/disabled states, controlled/uncontrolled selection, one tab stop on the checked (or first enabled) radio, and orientation-specific arrow navigation that transfers actual GPUI focus; `Field::configure` propagates Field label, required state, and validation/help description; native input, `aria-invalid` and `aria-required` mapping remain open |
| Rating | 7 | Rating | Dedicated star/half-star visuals, standalone RatingItem, controlled/uncontrolled value, read-only/disabled, hover, keyboard and callbacks, all four React sizes, and custom per-radio item labels; custom filled/outline icon slots and exact SVG fidelity remain open |
| RatingDisplay | 8 | Stateless | Dedicated compact/full stars, value/count formatting, color and accessible summary |
| SearchBox | 8 | TextInput, ComboBox | Dedicated search-role editor (including native search type and default dismiss action) with native GPUI text input and IME composition, marked-text underlining, painted caret/selection with horizontal caret-follow scrolling, pointer selection, controlled/uncontrolled value, clear action that restores focus and respects disabled/read-only, submit callback, prefix/suffix and keyboard editing/clipboard; explicit `Field::configure` propagates label, required, size, validation and help text; arbitrary React slots remain open |
| Select | 6 | ComboBox, selection | Dedicated select-only control with grouped options, disabled policy, value selection, type-to-select and arrows/Home/End/Escape/Enter; native platform menu, form serialization and complete React slots remain open |
| Skeleton | 6 | Stateless | Native rectangle/square/circle/text primitives with 20 source size choices, opaque/translucent stencil colors, three-second wave or one-second pulse animation, and a static reduced-motion state. Skeleton::configure_item passes group defaults to SkeletonItem, while item-level size/shape/animation/appearance override them. React's implicit context, wrapper slot props and busy ARIA state remain platform/API gaps |
| Slider | 7 | Numeric | Dedicated controlled/uncontrolled scalar slider, min/max clamping, step snapping, marks, horizontal/vertical orientation with ARIA orientation, pointer click/drag, disabled state, and Arrow/Page/Home/End keyboard handling with numeric ARIA values; `Field::configure` applies Field label, required state, size and description. The pinned React source has no range or second-thumb API. Native range-input semantics, complete input/rail/thumb slots, RTL styling and touch input remain platform gaps |
| SpinButton | 10 | Numeric | Dedicated editable numeric draft with GPUI native text-input/IME, UTF-16 ranges, marked-text underlining, painted caret/range, pointer selection, clipboard editing, Enter/blur commit and Escape cancel, increment/decrement from the draft value, independently configurable min/max/step/stepPage, step-derived precision and explicit positive or negative precision, controlled/uncontrolled nullable values and formatted `displayValue`, React-shaped numeric/display change payloads, small/medium sizes, outline/underline/filled appearances, disabled/read-only/required/invalid states, Arrow/Page/Home/End shortcuts and pressed-key state, and mouse hold-repeat with acceleration; `Field::configure` propagates label, required, size and validation/help text; full React slot parity remains open |
| Spinner | 4 | Stateless | Native progress role (customizable), primary/inverted color, all eight Fluent sizes, label styling and above/below/before/after placement, 1.5s rotation (1.8s with reduced motion), and mount delay that hides both spinner and label until elapsed; exact animated arc/tail artwork, arbitrary spinner/label slots, and React label-ID relationship remain open |
| SwatchPicker | 12 | Selection | Dedicated grid/row and swatch parts, controlled/uncontrolled selection, disabled items, size/shape/spacing, Arrow-mode focus transfer without implicit selection, Tab-mode per-swatch stops, and click/Enter/Space selection; upstream defaults to row, and native `aria-checked`, rich swatch slots, and child/context composition remain open |
| Switch | 7 | Check | Dedicated switch track/thumb, switch role, controlled/uncontrolled checked state, keyboard activation, disabled-focusable focus without state changes, disabled/read-only behavior, change callback, label before/after/above, and small/medium sizes; `Field::configure` propagates label, required/invalid state, size and validation/help description; native input and label-for wiring remain open |
| TabList | 13 | Selection | Dedicated tab anatomy, panels, variants, disabled items, orientation, controlled/uncontrolled value and manual/automatic activation; selected (or first enabled) tab is the tab-entry stop, arrow/Home/End navigation transfers actual GPUI focus, and `selectTabOnFocus` selects on focus; React content-reserved-space and arbitrary slot/context composition remain open |
| Table | 23 | Selection | Dedicated table/row/cell anatomy and exported cell/header/body/layout/actions builders, sortable columns, controlled/uncontrolled row selection, disabled rows, subtle/transparent appearance and density; resize-handle integration, reorder, virtualization, and React context/slot parity remain open |
| Tag/InteractionTag | 11 | Selection | Dedicated button semantics, appearance/shape/size, disabled state and controlled/uncontrolled selection; TagGroup context slot composition remains open |
| Tag/Tag | 10 | Selection | Dedicated filled/outline/brand appearance, rounded/circular shape, three sizes, icon/media/secondary text, disabled/selected/dismissible slots |
| Tag/TagGroup | 6 | Selection | Dedicated wrapped list, controlled/uncontrolled multi-selection, disabled policy, appearance/size and dismiss callbacks; overflow measurement remains open |
| TagPicker | 14 | TextInput, ComboBox, selection | Controlled/default open and selection values, selection/open callbacks, `noPopover`, selected option semantics, grouped/filterable options with disabled items remaining keyboard-active, cursor/range edits and clipboard shortcuts, GPUI native input/IME for the embedded editor and public TagPickerInput part, UTF-16 selection ranges, marked-text underlining, caret/range painting and pointer selection, click selection closes while Enter selection stays open, Escape/Tab dismissal and input/tag focus transfer with Backspace chip removal, plus viewport-aware anchored list positioning; complete React context/slot behavior remains open |
| TeachingPopover | 5 | Overlay, carousel | Dedicated trigger, surface, title/header/body/footer, carousel/card/nav/page-count parts; root supports controlled/uncontrolled visibility and step, keyboard left/right/Escape, step count, previous/next/finish, arrow/placement/appearance, callbacks, outside dismissal, viewport-aware anchored placement with arrow direction following measured flips, initial close-button focus, trigger-focus restore, and Tab/Shift+Tab wrapping across its controls; native portal, carousel motion and shared-context composition remain open |
| Text | 10 | Stateless | Fluent numeric sizes with token line heights, all 17 React typography presets, base/monospace/numeric font choices, regular/medium/semibold/bold weights, wrapping, alignment, emphasis, truncation and line clamp; semantic HTML tag selection and platform-specific numeric-font fallback remain open |
| Textarea | 8 | TextInput | Dedicated multiline editor with native GPUI text input and IME composition, marked-text underlining, wrapped caret/selection painting and caret-follow scrolling, pointer selection, grapheme-aware deletion, visual-line Home/End/Up/Down plus document Home/End shortcuts, clipboard operations, controlled/uncontrolled value, native two-row default, UTF-16 length limit, validation states and pointer resizing on the upstream horizontal/vertical/both axes; explicit `Field::configure` propagates label, required, size, validation and help text; arbitrary slots remain open |
| Toast | 20 | Toast lifecycle | Dedicated intent/appearance, timeout with optional hover pause, manual and Delete-key dismissal, and action callback; each toast is a focusable list item, and the Toaster host supports priority queues, visible limits, update/play/pause/dismiss, positions/offset and lifecycle callbacks, pauses all toast timers when focus enters the host and resumes them when focus leaves, moves focus between toast containers with ArrowUp/ArrowDown, and returns focus to the newest remaining visible toast when a focused toast closes. Window-blur pausing, restoration to the pre-shortcut external focus target, limited-trap focus behavior, portal mounting, progress slot and unmounted status remain open |
| Toolbar | 15 | Action, selection | Dedicated toolbar role/orientation, icon and text controls, action/toggle/radio item models, controlled/default checked values with callbacks, pressed/disabled states, one tab stop, circular arrow navigation on both axes that transfers focus to the active control, and source small/medium/large root padding with size inheritance for toggle/radio controls; composed-part context wiring, groups, overflow, and remaining React slot props stay open |
| Tooltip | 12 | Overlay | Dedicated hover/focus show delay, hover hide delay, immediate blur/Escape dismissal, keeps the tooltip open while the pointer moves from trigger to content, controlled visibility callbacks, one-visible-tooltip-per-app behavior with immediate takeover, label/description relationship, normal/inverted appearance, rich content view, placement, arrow and viewport-aware anchored placement; arrow direction follows measured placement after a flip. Arbitrary child-trigger composition, document-visibility dismissal, native portal, rich-content ARIA ID relationships, and keyboard focus-visible styling remain open |
| TimePicker | 0 | Time input, ComboBox | Native Combobox composition with controlled/default selected time and open state, half-open generated ranges, overnight ranges, increment, h11/h12/h23/h24 display, optional seconds, strict/freeform parse results and bounds validation; locale-dependent JavaScript formatting, timezone/DST anchor parity and full field/context/slot behavior remain open |
| Tree | 24 | Tree, selection | Dedicated nested tree and FlatTree-compatible rows, expansion, single/multiselect checked state, keyboard arrows/Home/End/typeahead with actual focus transfer, disabled items, descriptions, accessible levels/set positions, Enter activation, and Space selection without branch expansion; treegrid action navigation, flat parent-value model, collapse motion and React slot parity remain open |

## Not implemented or not validated

- The component-specific ports still have source-level gaps recorded in the
  table. The full React implementation is much larger than the Storybook index;
  see the package/source/test counts in the upstream audit.
- The 638 upstream stories are not replicated one-for-one. The gallery shows
  the names as a coverage checklist; it does not assert story parity.
- Remaining source gaps include some component icons/slots, motion, pointer
  behavior, full keyboard contracts, layout/virtualization, overlay positioning,
  focus trapping, native range-input semantics for Slider, and screen reader
  behavior.
- GPUI 0.3.0 does not expose every AccessKit state through the current Div API;
  required is announced in the label, but disabled-option and several form
  validity states are not mapped to dedicated accessibility states.
- There are no visual golden images or upstream screenshot comparisons yet.
- Date/time compatibility packages do not appear in the imported 68-page
  Storybook catalog. Their public source APIs and remaining native gaps are
  listed above and in [REACT_SOURCE_REVIEW.md](REACT_SOURCE_REVIEW.md).

This crate has not migrated any Superior application component. See
[VISUAL_VALIDATION.md](VISUAL_VALIDATION.md) and
[PLATFORM_COMPATIBILITY.md](PLATFORM_COMPATIBILITY.md) for validation limits.
