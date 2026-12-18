# Fluent UI React source audit

The source reference is Microsoft's Fluent UI repository at commit `ec1e636931db09cf6e2138af77e8f6835ce9bc2e` (Storybook 9.75.3). The React component packages are unchanged from the prior inventory commit `24d5de1820cf21c3336cdea945c8142571ad95ba`; the intervening upstream commit only applies web-components package updates. The checkout used to produce this inventory is research-only and is not a crate dependency. Production stays Rust/GPUI; no React, TypeScript, Node runtime, HTML, or webview is included.

The Storybook catalog has 68 docs entries and 638 stories. The mapped React packages contain 2548 component source files and 555 test files across those packages. Each docs entry maps to its package spec (when present), implementation modules, and tests below. The indexed docs entries are a reference inventory, not an implementation parity claim.

The umbrella package `@fluentui/react-components@9.75.3` re-exports 199 public component implementations from 50 packages. `data/react_component_api_catalog.json` indexes each implementation, its props type when present, and package tests. These component APIs include composable parts with no standalone Storybook docs page.

| Fluent docs entry | React package | Package version | Source spec | Component source files | Test files | Source modules |
| --- | --- | ---: | --- | ---: | ---: | --- |
| Accordion | `react-accordion` | 9.12.6 | `packages/react-components/react-accordion/library/docs/Spec.md` | 36 | 9 | Accordion, AccordionHeader, AccordionItem, AccordionPanel |
| Avatar | `react-avatar` | 9.11.11 | `packages/react-components/react-avatar/library/docs/Spec.md` | 32 | 8 | Avatar, AvatarGroup, AvatarGroupItem, AvatarGroupPopover |
| AvatarGroup | `react-avatar` | 9.11.11 | `packages/react-components/react-avatar/library/docs/Spec.md` | 32 | 8 | Avatar, AvatarGroup, AvatarGroupItem, AvatarGroupPopover |
| Badge/Badge | `react-badge` | 9.5.9 | `packages/react-components/react-badge/library/docs/Spec.md` | 20 | 3 | Badge, CounterBadge, PresenceBadge |
| Badge/Counter Badge | `react-badge` | 9.5.9 | `packages/react-components/react-badge/library/docs/Spec.md` | 20 | 3 | Badge, CounterBadge, PresenceBadge |
| Badge/PresenceBadge | `react-badge` | 9.5.9 | `packages/react-components/react-badge/library/docs/Spec.md` | 20 | 3 | Badge, CounterBadge, PresenceBadge |
| Breadcrumb | `react-breadcrumb` | 9.4.9 | `packages/react-components/react-breadcrumb/library/docs/Spec.md` | 32 | 6 | Breadcrumb, BreadcrumbButton, BreadcrumbDivider, BreadcrumbItem |
| Button/Button | `react-button` | 9.11.4 | `packages/react-components/react-button/library/docs/Spec.md` | 40 | 11 | Button, CompoundButton, MenuButton, SplitButton, ToggleButton |
| Button/CompoundButton | `react-button` | 9.11.4 | `packages/react-components/react-button/library/docs/Spec.md` | 40 | 11 | Button, CompoundButton, MenuButton, SplitButton, ToggleButton |
| Button/MenuButton | `react-button` | 9.11.4 | `packages/react-components/react-button/library/docs/Spec.md` | 40 | 11 | Button, CompoundButton, MenuButton, SplitButton, ToggleButton |
| Button/SplitButton | `react-button` | 9.11.4 | `packages/react-components/react-button/library/docs/Spec.md` | 40 | 11 | Button, CompoundButton, MenuButton, SplitButton, ToggleButton |
| Button/ToggleButton | `react-button` | 9.11.4 | `packages/react-components/react-button/library/docs/Spec.md` | 40 | 11 | Button, CompoundButton, MenuButton, SplitButton, ToggleButton |
| Card/Card | `react-card` | 9.7.5 | `packages/react-components/react-card/library/docs/Spec.md` | 34 | 6 | Card, CardFooter, CardHeader, CardPreview |
| Card/CardFooter | `react-card` | 9.7.5 | `packages/react-components/react-card/library/docs/Spec.md` | 34 | 6 | Card, CardFooter, CardHeader, CardPreview |
| Card/CardHeader | `react-card` | 9.7.5 | `packages/react-components/react-card/library/docs/Spec.md` | 34 | 6 | Card, CardFooter, CardHeader, CardPreview |
| Card/CardPreview | `react-card` | 9.7.5 | `packages/react-components/react-card/library/docs/Spec.md` | 34 | 6 | Card, CardFooter, CardHeader, CardPreview |
| Carousel/Carousel | `react-carousel` | 9.9.17 | `packages/react-components/react-carousel/library/docs/Spec.md` | 81 | 10 | Carousel, CarouselAutoplayButton, CarouselButton, CarouselCard, CarouselNav, CarouselNavButton, CarouselNavContainer, CarouselNavImageButton, CarouselSlider, CarouselViewport |
| Carousel/CarouselNav | `react-carousel` | 9.9.17 | `packages/react-components/react-carousel/library/docs/Spec.md` | 81 | 10 | Carousel, CarouselAutoplayButton, CarouselButton, CarouselCard, CarouselNav, CarouselNavButton, CarouselNavContainer, CarouselNavImageButton, CarouselSlider, CarouselViewport |
| Checkbox | `react-checkbox` | 9.6.7 | `packages/react-components/react-checkbox/library/docs/Spec.md` | 7 | 1 | Checkbox |
| ColorPicker | `react-color-picker` | 9.3.4 | `packages/react-components/react-color-picker/library/docs/Spec.md` | 44 | 15 | AlphaSlider, ColorArea, ColorPicker, ColorSlider |
| Combobox | `react-combobox` | 9.17.10 | `packages/react-components/react-combobox/library/docs/Spec.md` | 41 | 9 | Combobox, Dropdown, Listbox, Option, OptionGroup |
| DataGrid | `react-table` | 9.20.0 | `packages/react-components/react-table/library/docs/Spec.md` | 135 | 36 | DataGrid, DataGridBody, DataGridCell, DataGridHeader, DataGridHeaderCell, DataGridRow, DataGridSelectionCell, Table, TableBody, TableCell, TableCellActions, TableCellLayout, TableHeader, TableHeaderCell, TableResizeHandle, TableRow, TableSelectionCell |
| Dialog | `react-dialog` | 9.18.7 | `packages/react-components/react-dialog/library/docs/Spec.md` | 54 | 8 | Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, DialogTrigger |
| Divider | `react-divider` | 9.7.7 | `packages/react-components/react-divider/library/docs/Spec.md` | 7 | 1 | Divider |
| Drawer | `react-drawer` | 9.13.6 | `packages/react-components/react-drawer/library/docs/Spec.md` | 68 | 10 | Drawer, DrawerBody, DrawerFooter, DrawerHeader, DrawerHeaderNavigation, DrawerHeaderTitle, InlineDrawer, OverlayDrawer |
| Dropdown | `react-combobox` | 9.17.10 | `packages/react-components/react-combobox/library/docs/Spec.md` | 41 | 9 | Combobox, Dropdown, Listbox, Option, OptionGroup |
| Field | `react-field` | 9.5.7 | `packages/react-components/react-field/library/docs/Spec.md` | 10 | 3 | Field |
| FluentProvider | `react-provider` | 9.22.24 | `No package spec` | 17 | 8 | FluentProvider |
| Image | `react-image` | 9.4.7 | `packages/react-components/react-image/library/docs/Spec.md` | 7 | 1 | Image |
| InfoLabel | `react-infolabel` | 9.4.29 | `packages/react-components/react-infolabel/library/docs/Spec.md` | 16 | 2 | InfoButton, InfoLabel |
| Input | `react-input` | 9.8.10 | `packages/react-components/react-input/library/docs/Spec.md` | 8 | 2 | Input |
| Label | `react-label` | 9.4.7 | `packages/react-components/react-label/library/docs/Spec.md` | 7 | 1 | Label |
| Link | `react-link` | 9.8.7 | `packages/react-components/react-link/library/docs/Spec.md` | 9 | 2 | Link |
| List | `react-list` | 9.7.1 | `packages/react-components/react-list/library/docs/Spec.md` | 20 | 5 | List, ListItem |
| Menu/Menu | `react-menu` | 9.25.10 | `packages/react-components/react-menu/library/docs/Spec.md` | 114 | 27 | Menu, MenuDivider, MenuGroup, MenuGroupHeader, MenuItem, MenuItemCheckbox, MenuItemLink, MenuItemRadio, MenuItemSwitch, MenuList, MenuPopover, MenuSplitGroup, MenuTrigger |
| Menu/MenuList | `react-menu` | 9.25.10 | `packages/react-components/react-menu/library/docs/Spec.md` | 114 | 27 | Menu, MenuDivider, MenuGroup, MenuGroupHeader, MenuItem, MenuItemCheckbox, MenuItemLink, MenuItemRadio, MenuItemSwitch, MenuList, MenuPopover, MenuSplitGroup, MenuTrigger |
| MessageBar | `react-message-bar` | 9.7.10 | `packages/react-components/react-message-bar/library/docs/Spec.md` | 44 | 7 | MessageBar, MessageBarActions, MessageBarBody, MessageBarGroup, MessageBarTitle |
| Nav | `react-nav` | 9.4.11 | `No package spec` | 122 | 23 | AppItem, AppItemStatic, Hamburger, Nav, NavCategory, NavCategoryItem, NavDivider, NavDrawer, NavDrawerBody, NavDrawerFooter, NavDrawerHeader, NavItem, NavSectionHeader, NavSubItem, NavSubItemGroup, SplitNavItem |
| Overflow | `react-overflow` | 9.9.6 | `No package spec` | 15 | 6 | Overflow, OverflowDivider, OverflowItem, OverflowReorderObserver |
| Persona | `react-persona` | 9.7.13 | `packages/react-components/react-persona/library/docs/Spec.md` | 7 | 1 | Persona |
| Popover | `react-popover` | 9.14.11 | `packages/react-components/react-popover/library/docs/Spec.md` | 24 | 4 | Popover, PopoverSurface, PopoverTrigger |
| Portal/Portal | `react-portal` | 9.8.18 | `packages/react-components/react-portal/library/docs/Spec.md` | 10 | 4 | Portal |
| Portal/toMountNodeProps | `react-portal` | 9.8.18 | `packages/react-components/react-portal/library/docs/Spec.md` | 10 | 4 | Portal |
| ProgressBar | `react-progress` | 9.5.8 | `packages/react-components/react-progress/library/docs/Spec.md` | 8 | 3 | ProgressBar |
| RadioGroup | `react-radio` | 9.6.8 | `packages/react-components/react-radio/library/docs/Spec.md` | 14 | 2 | Radio, RadioGroup |
| Rating | `react-rating` | 9.4.9 | `packages/react-components/react-rating/library/docs/Spec.md` | 23 | 3 | Rating, RatingDisplay, RatingItem |
| RatingDisplay | `react-rating` | 9.4.9 | `packages/react-components/react-rating/library/docs/Spec.md` | 23 | 3 | Rating, RatingDisplay, RatingItem |
| SearchBox | `react-search` | 9.4.10 | `packages/react-components/react-search/library/docs/Spec.md` | 7 | 1 | SearchBox |
| Select | `react-select` | 9.5.9 | `packages/react-components/react-select/library/docs/Spec.md` | 7 | 1 | Select |
| Skeleton | `react-skeleton` | 9.7.8 | `packages/react-components/react-skeleton/library/docs/Spec.md` | 15 | 2 | Skeleton, SkeletonItem |
| Slider | `react-slider` | 9.6.9 | `packages/react-components/react-slider/library/docs/Spec.md` | 10 | 1 | Slider |
| SpinButton | `react-spinbutton` | 9.6.9 | `packages/react-components/react-spinbutton/library/docs/Spec.md` | 7 | 4 | SpinButton |
| Spinner | `react-spinner` | 9.8.8 | `packages/react-components/react-spinner/library/docs/Spec.md` | 7 | 1 | Spinner |
| SwatchPicker | `react-swatch-picker` | 9.6.4 | `packages/react-components/react-swatch-picker/library/docs/Spec.md` | 44 | 12 | ColorSwatch, EmptySwatch, ImageSwatch, SwatchPicker, SwatchPickerRow |
| Switch | `react-switch` | 9.7.8 | `packages/react-components/react-switch/library/docs/Spec.md` | 7 | 1 | Switch |
| TabList | `react-tabs` | 9.12.7 | `packages/react-components/react-tabs/library/docs/Spec.md` | 18 | 3 | Tab, TabList |
| Table | `react-table` | 9.20.0 | `packages/react-components/react-table/library/docs/Spec.md` | 135 | 36 | DataGrid, DataGridBody, DataGridCell, DataGridHeader, DataGridHeaderCell, DataGridRow, DataGridSelectionCell, Table, TableBody, TableCell, TableCellActions, TableCellLayout, TableHeader, TableHeaderCell, TableResizeHandle, TableRow, TableSelectionCell |
| Tag/InteractionTag | `react-tags` | 9.9.10 | `packages/react-components/react-tags/library/docs/Spec.md` | 43 | 10 | InteractionTag, InteractionTagPrimary, InteractionTagSecondary, Tag, TagGroup |
| Tag/Tag | `react-tags` | 9.9.10 | `packages/react-components/react-tags/library/docs/Spec.md` | 43 | 10 | InteractionTag, InteractionTagPrimary, InteractionTagSecondary, Tag, TagGroup |
| Tag/TagGroup | `react-tags` | 9.9.10 | `packages/react-components/react-tags/library/docs/Spec.md` | 43 | 10 | InteractionTag, InteractionTagPrimary, InteractionTagSecondary, Tag, TagGroup |
| TagPicker | `react-tag-picker` | 9.11.0 | `packages/react-components/react-tag-picker/library/docs/Spec.md` | 63 | 13 | TagPicker, TagPickerButton, TagPickerControl, TagPickerGroup, TagPickerInput, TagPickerList, TagPickerOption, TagPickerOptionGroup |
| TeachingPopover | `react-teaching-popover` | 9.7.10 | `packages/react-components/react-teaching-popover/library/docs/Spec.md` | 121 | 23 | TeachingPopover, TeachingPopoverBody, TeachingPopoverCarousel, TeachingPopoverCarouselCard, TeachingPopoverCarouselFooter, TeachingPopoverCarouselFooterButton, TeachingPopoverCarouselNav, TeachingPopoverCarouselNavButton, TeachingPopoverCarouselPageCount, TeachingPopoverFooter, TeachingPopoverHeader, TeachingPopoverSurface, TeachingPopoverTitle, TeachingPopoverTrigger |
| Text | `react-text` | 9.6.22 | `packages/react-components/react-text/library/docs/Spec.md` | 76 | 18 | Text, presets |
| Textarea | `react-textarea` | 9.7.9 | `packages/react-components/react-textarea/library/docs/Spec.md` | 8 | 2 | Textarea |
| Toast | `react-toast` | 9.8.6 | `packages/react-components/react-toast/library/docs/Spec.md` | 69 | 18 | AriaLive, Timer, Toast, ToastBody, ToastContainer, ToastFooter, ToastTitle, ToastTrigger, Toaster |
| Toolbar | `react-toolbar` | 9.8.8 | `packages/react-components/react-toolbar/library/docs/Spec.md` | 50 | 12 | Toolbar, ToolbarButton, ToolbarDivider, ToolbarGroup, ToolbarRadioButton, ToolbarRadioGroup, ToolbarToggleButton |
| Tooltip | `react-tooltip` | 9.10.9 | `packages/react-components/react-tooltip/library/docs/Spec.md` | 11 | 1 | Tooltip |
| Tree | `react-tree` | 9.17.2 | `packages/react-components/react-tree/library/docs/Spec.md` | 55 | 10 | FlatTree, FlatTreeItem, Tree, TreeItem, TreeItemLayout, TreeItemPersonaLayout |

## Additional desktop compatibility components

Calendar, DatePicker, and TimePicker are public Microsoft Fluent packages but are not re-exported by `@fluentui/react-components` and have no entries in its 68-page Storybook index. Their stable compatibility packages are audited separately; the exported calendar parts are included because consumers can compose them directly.

| Package | Version | Public UI components in scope | Source files | Test files | Scope note |
| --- | ---: | --- | ---: | ---: | --- |
| `@fluentui/react-calendar-compat` | 0.4.9 | Calendar, CalendarDay, CalendarDayGrid, CalendarMonth, CalendarYear | 65 | 7 | Calendar and its public picker parts are outside the react-components umbrella. |
| `@fluentui/react-datepicker-compat` | 0.6.42 | DatePicker | 14 | 2 | DatePicker is published separately and composes Calendar, Input, and positioning. |
| `@fluentui/react-timepicker-compat` | 0.4.44 | TimePicker | 12 | 2 | TimePicker is published separately and composes Combobox with time validation. |

## Port status

This audit points to the full React implementation, specs, and tests; it does not copy React into this crate. A component is marked implemented only when its Rust/GPUI anatomy and user-visible behavior exist in native code. Catalog wrappers and Storybook story names are not counted as ports. See [COMPONENT_COVERAGE.md](COMPONENT_COVERAGE.md) for native implementation status.

## Public React component inventory

The source-level inventory is generated from `packages/react-components/react-components/src/index.ts` at the pinned commit. It includes 199 component implementations that the umbrella package publicly re-exports; this is broader than the 68-page Storybook list.

The desktop compatibility packages listed above are separate source baselines and are not counted among those 199 exports.

For component-level source paths reviewed for interactions, see [REACT_SOURCE_REVIEW.md](REACT_SOURCE_REVIEW.md).


## Combobox source paths reviewed

- `packages/react-components/react-combobox/library/docs/Spec.md`
- `packages/react-components/react-combobox/library/src/components/Combobox/useCombobox.tsx`
- `packages/react-components/react-combobox/library/src/components/Combobox/useInputTriggerSlot.ts`
- `packages/react-components/react-combobox/library/src/components/Dropdown/useDropdown.tsx`
- `packages/react-components/react-combobox/library/src/components/Dropdown/useButtonTriggerSlot.ts`
- `packages/react-components/react-combobox/library/src/components/Option/useOption.tsx`
- `packages/react-components/react-combobox/library/src/utils/useComboboxBaseState.ts`
- `packages/react-components/react-combobox/library/src/utils/useSelection.ts`
- `packages/react-components/react-combobox/library/src/utils/dropdownKeyActions.ts`

## Accordion source paths reviewed

- `packages/react-components/react-accordion/library/docs/Spec.md`
- `packages/react-components/react-accordion/library/src/components/Accordion/useAccordion.ts`
- `packages/react-components/react-accordion/library/src/components/AccordionItem/useAccordionItem.ts`
- `packages/react-components/react-accordion/library/src/components/AccordionHeader/useAccordionHeader.tsx`
- `packages/react-components/react-accordion/library/src/components/Accordion/useAccordionContextValues.ts`
- `packages/react-components/react-accordion/library/src/components/AccordionItem/useAccordionItemContextValues.ts`

## Overflow source paths reviewed

- `packages/react-components/priority-overflow/src/overflowManager.ts`
- `packages/react-components/priority-overflow/src/priorityQueue.ts`
- `packages/react-components/react-overflow/library/src/components/Overflow/useOverflow.ts`
- `packages/react-components/react-overflow/library/src/components/Overflow/Overflow.types.ts`
- `packages/react-components/react-overflow/library/src/components/OverflowItem/useOverflowItem.ts`
- `packages/react-components/react-overflow/library/src/components/OverflowItem/OverflowItem.types.ts`
- `packages/react-components/react-overflow/library/src/components/OverflowDivider/OverflowDivider.tsx`
- `packages/react-components/react-overflow/library/src/components/OverflowReorderObserver/OverflowReorderObserver.tsx`
- `packages/react-components/react-overflow/library/src/useOverflowContainer.ts`

## Numeric control source paths reviewed

- `packages/react-components/react-slider/library/src/components/Slider/useSlider.ts`
- `packages/react-components/react-slider/library/src/components/Slider/useSliderState.tsx`
- `packages/react-components/react-spinbutton/library/src/components/SpinButton/useSpinButton.tsx`
- `packages/react-components/react-spinbutton/library/src/utils/precision.ts`
- `packages/react-components/react-spinbutton/library/src/utils/clamp.ts`
- `packages/react-components/react-spinbutton/library/src/utils/getBound.ts`

## Text input source paths reviewed

- `packages/react-components/react-input/library/src/components/Input/useInput.ts`
- `packages/react-components/react-search/library/src/components/SearchBox/useSearchBox.tsx`
- `packages/react-components/react-textarea/library/src/components/Textarea/useTextarea.ts`
- `packages/react-components/react-field/library/src/components/Field/useField.tsx`
