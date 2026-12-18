# React source behavior review

## Pinned source

The Fluent UI React source reviewed for the main component package is
[`microsoft/fluentui` commit `ec1e636931db09cf6e2138af77e8f6835ce9bc2e](https://github.com/microsoft/fluentui/tree/ec1e636931db09cf6e2138af77e8f6835ce9bc2e),
which contains `@fluentui/react-components@9.75.3`. The separate stable
compatibility packages are `@fluentui/react-calendar-compat@0.4.9`,
`@fluentui/react-datepicker-compat@0.6.42`, and
`@fluentui/react-timepicker-compat@0.4.44` at the same repository commit.
They are not re-exported by the umbrella package; the native desktop scope
tracks their public controls and parts separately.

## Components whose behavior has been traced to source

The paths below point to implementation hooks, utility algorithms, specs, and
tests. The crate's own `COMPONENT_COVERAGE.md` records the Rust port and its
remaining differences.

### Buttons and check controls

- `packages/react-components/react-button/library/src/components/MenuButton/useMenuButton.tsx`
- `packages/react-components/react-button/library/src/components/SplitButton/useSplitButton.ts`
- `packages/react-components/react-button/library/src/components/ToggleButton/useToggleButton.ts`
- `packages/react-components/react-button/library/src/utils/useToggleState.ts`
- `packages/react-components/react-button/library/src/components/ToggleButton/ToggleButton.test.tsx`
- `packages/react-components/react-checkbox/library/src/components/Checkbox/useCheckbox.tsx`
- `packages/react-components/react-checkbox/library/src/components/Checkbox/useCheckboxStyles.styles.ts`
- `packages/react-components/react-checkbox/library/src/components/Checkbox/Checkbox.test.tsx`
- `packages/react-components/react-switch/library/src/components/Switch/useSwitch.tsx`
- `packages/react-components/react-switch/library/src/components/Switch/useSwitchStyles.styles.ts`
- `packages/react-components/react-switch/library/src/components/Switch/Switch.test.tsx`
- `packages/react-components/react-infolabel/library/src/components/InfoButton/useInfoButton.tsx`
- `packages/react-components/react-infolabel/library/src/components/InfoButton/InfoButton.types.ts`
- `packages/react-components/react-infolabel/library/src/components/InfoButton/useInfoButtonStyles.styles.ts`

### Badges

- `packages/react-components/react-badge/library/src/components/Badge/useBadge.ts`
- `packages/react-components/react-badge/library/src/components/Badge/Badge.types.ts`
- `packages/react-components/react-badge/library/src/components/Badge/useBadgeStyles.styles.ts`
- `packages/react-components/react-badge/library/src/components/PresenceBadge/usePresenceBadge.tsx`
- `packages/react-components/react-badge/library/src/components/PresenceBadge/usePresenceBadgeStyles.styles.ts`
- `packages/react-components/react-badge/library/src/components/PresenceBadge/presenceIcons.ts`
- `packages/react-components/react-badge/library/src/components/PresenceBadge/PresenceBadge.test.tsx`

### Text

- `packages/react-components/react-text/library/src/components/Text/useText.ts`
- `packages/react-components/react-text/library/src/components/Text/Text.types.ts`
- `packages/react-components/react-text/library/src/components/presets/Body1Strong/useBody1StrongStyles.styles.ts`
- `packages/react-components/react-text/library/src/components/presets/Display/useDisplayStyles.styles.ts`

### Image

- `packages/react-components/react-image/library/src/components/Image/useImage.ts`
- `packages/react-components/react-image/library/src/components/Image/useImageStyles.styles.ts`
- `packages/react-components/react-image/library/src/components/Image/Image.types.ts`

### Avatar

- `packages/react-components/react-avatar/library/src/components/Avatar/useAvatar.tsx`
- `packages/react-components/react-avatar/library/src/components/Avatar/Avatar.types.ts`
- `packages/react-components/react-avatar/library/src/components/Avatar/useAvatarStyles.styles.ts`
- `packages/react-components/react-avatar/library/src/components/AvatarGroup/useAvatarGroup.tsx`
- `packages/react-components/react-avatar/library/src/components/AvatarGroupPopover/useAvatarGroupPopover.tsx`
- `packages/react-components/react-avatar/library/src/components/AvatarGroupPopover/AvatarGroupPopover.types.ts`
- `packages/react-components/react-avatar/library/src/components/AvatarGroup/AvatarGroup.cy.tsx`

### Cards

- `packages/react-components/react-card/library/src/components/Card/useCard.ts`
- `packages/react-components/react-card/library/src/components/Card/useCardSelectable.ts`
- `packages/react-components/react-card/library/src/components/Card/Card.types.ts`
- `packages/react-components/react-card/library/src/components/Card/renderCard.tsx`
- `packages/react-components/react-card/library/src/components/Card/useCardStyles.styles.ts`
- `packages/react-components/react-card/library/src/components/Card/useCardSelectable.test.ts`

The React Card derives interactivity from pointer handlers and defaults an
interactive, non-selectable card to `focusMode="no-tab"`; selectable cards
instead expose a visually hidden, keyboard-focusable checkbox. `floatingAction`
replaces that checkbox and sits in the upper-right corner. Selection is
controlled or uncontrolled, Enter activates the card, and focus on the checkbox
draws an outline around the card. The GPUI port now provides these dedicated
slots and a hidden checkbox with Space activation and a focus outline. GPUI now
maps no-tab to Enter-to-enter/Tab-trap/Escape-to-exit, tab-exit to Enter-to-enter
and Tab exit at the group's boundary, and tab-only to direct Tab traversal.
The GPUI root now suppresses its selection action while a descendant focusable
control owns focus, so Enter on a child button does not toggle the Card. GPUI's
click event does not expose the React event target, so this is still an
approximation of the source predicate for nonfocusable clicks and custom
floating-action controls. Checkbox slot activation/labels and CardHeader
reference wiring also remain open.

The checked-control review distinguishes native checkbox activation from
button activation, mixed checkbox state, switch label/size variants, and
`disabledFocusable` state retention. Button menus are slot compositions over
Menu context in React; the GPUI roots keep standalone state because this crate
does not provide React context or arbitrary JSX slots.

### Calendar, DatePicker, and TimePicker

- `packages/react-components/react-calendar-compat/library/src/components/Calendar/Calendar.tsx`
- `packages/react-components/react-calendar-compat/library/src/components/Calendar/Calendar.types.ts`
- `packages/react-components/react-calendar-compat/library/src/components/CalendarDay/CalendarDay.tsx`
- `packages/react-components/react-calendar-compat/library/src/components/CalendarDay/CalendarDay.types.ts`
- `packages/react-components/react-calendar-compat/library/src/components/CalendarDayGrid/CalendarDayGrid.tsx`
- `packages/react-components/react-calendar-compat/library/src/components/CalendarMonth/CalendarMonth.tsx`
- `packages/react-components/react-calendar-compat/library/src/components/CalendarYear/CalendarYear.tsx`
- `packages/react-components/react-calendar-compat/library/src/utils/dateMath/dateMath.ts`
- `packages/react-components/react-calendar-compat/library/src/utils/dateGrid/getDayGrid.ts`
- `packages/react-components/react-calendar-compat/library/src/utils/dateGrid/getBoundedDateRange.ts`
- `packages/react-components/react-calendar-compat/library/src/utils/dateGrid/findAvailableDate.ts`
- `packages/react-components/react-calendar-compat/library/src/components/Calendar/Calendar.test.tsx`
- `packages/react-components/react-datepicker-compat/library/src/components/DatePicker/useDatePicker.tsx`
- `packages/react-components/react-datepicker-compat/library/src/components/DatePicker/DatePicker.types.ts`
- `packages/react-components/react-datepicker-compat/library/src/components/DatePicker/DatePicker.test.tsx`
- `packages/react-components/react-timepicker-compat/library/src/components/TimePicker/useTimePicker.tsx`
- `packages/react-components/react-timepicker-compat/library/src/components/TimePicker/timeMath.ts`
- `packages/react-components/react-timepicker-compat/library/src/components/TimePicker/TimePicker.types.ts`
- `packages/react-components/react-timepicker-compat/library/src/components/TimePicker/TimePicker.test.tsx`

The exported React `CalendarDay` is the whole month panel, not an individual
date cell. The GPUI API now models that panel with localized month navigation,
bounded previous/next callbacks, optional header/close actions, and a composed
`CalendarDayGrid`. Grid activation emits React-shaped selection ranges for day,
week, work-week, and month modes after min/max/restricted-date filtering. The
grid's `into_view` entity now transfers focus for arrow keys inside the central
weeks, uses RTL-safe left/right movement, skips restricted dates with the
source's directional fallback, and delegates edge-of-view movement through
`onNavigateDate`; its no-argument `render()` remains layout-only. The main
`Calendar` view has its own focus/navigation reducer. `CalendarMonth` now has
bounded year controls and month activation callbacks; `CalendarYear` has
bounded twelve-year range callbacks and year activation. These stateless GPUI
parts leave internal React range/year-picker state and direct roving focus to
their owner.

Calendar behavior includes controlled selection, separate navigated day/month,
date-range selection, min/max and restricted-date handling, locale week rules,
month/year views, and keyboard navigation. DatePicker composes Calendar with
Input and a popup; it validates text input on blur/dismiss and distinguishes
invalid, out-of-range, and required input. TimePicker generates half-open time
option ranges from start/end/increment, formats 12/24-hour values and seconds,
and supports freeform parsing with required/invalid/out-of-range results.

### Other source reviews

- Field: `react-field/library/src/components/Field/useFieldBase.tsx` and
  `react-field/library/src/contexts/useFieldControlProps.ts`; these generate the
  control/label/hint/validation IDs and merge required, size, label and
  validation state into controls.
- ProgressBar: `react-progress/library/src/components/ProgressBar/useProgressBar.tsx`,
  `useProgressBarStyles.styles.ts`, `progressBarMotions.ts`,
  `ProgressBar.types.ts`, `renderProgressBar.tsx`, and `ProgressBar.test.tsx`;
  these define value clamping, indeterminate ARIA omissions, Field integration,
  color/shape/thickness, the three-second slide, and reduced-motion opacity pulse.
- Spinner: `react-spinner/library/src/components/Spinner/useSpinner.tsx`,
  `useSpinnerStyles.styles.ts`, `renderSpinner.tsx`, and `Spinner.test.tsx`;
  these define delay-based visibility, all label positions, sizes, appearance,
  progress role, and reduced-motion timing.
- Skeleton: `react-skeleton/library/src/components/Skeleton/useSkeleton.ts`,
  `SkeletonItem/useSkeletonItem.tsx`, `Skeleton/useSkeletonStyles.styles.ts`,
  `SkeletonItem/useSkeletonItemStyles.styles.ts`, and the corresponding render
  functions; these define group defaults, shape/size inheritance, stencil colors,
  wave and pulse animations, and reduced-motion behavior.
- Combobox: `react-combobox/library/src/components/Combobox/useCombobox.tsx`,
  `Combobox/Combobox.test.tsx`, `Option/useOption.tsx`,
  `Dropdown/useDropdown.tsx`, `utils/useComboboxBaseState.ts`,
  `utils/useSelection.ts`, `utils/dropdownKeyActions.ts`; these define
  option collection updates, active-option recovery, open/close and selection
  control, Field integration, clear/expand triggers and keyboard contracts.
- TagPicker: `react-tag-picker/library/src/components/TagPicker/useTagPicker.ts`,
  `TagPickerInput/useTagPickerInput.tsx`, `TagPickerList/useTagPickerList.ts`,
  and `TagPickerOption/useTagPickerOption.ts`.
- Carousel: `react-carousel/library/src/components/Carousel/useCarousel.ts`,
  `CarouselNav/useCarouselNav.ts`, `CarouselNavButton/useCarouselNavButton.ts`,
  `CarouselButton/useCarouselButton.tsx`, `react-carousel/library/src/components/useEmblaCarousel.ts`,
  and `react-carousel/library/src/components/Carousel/Carousel.cy.tsx`.
- ColorPicker: `react-color-picker/library/src/components/ColorPicker/useColorPicker.ts`,
  `ColorArea/useColorArea.ts`, `ColorSlider/useColorSlider.ts`, and
  `AlphaSlider/useAlphaSlider.ts`.
- SwatchPicker: `react-swatch-picker/library/src/components/SwatchPicker/useSwatchPicker.ts`,
  `SwatchPicker/useSwatchPicker.test.tsx`, and
  `ColorSwatch/useColorSwatch.tsx`.
- Menu: `react-menu/library/src/components/Menu/useMenu.ts`,
  `MenuList/useMenuList.ts`, and `MenuItem/useMenuItem.tsx`.
- Accordion: `react-accordion/library/src/components/Accordion/useAccordion.ts`,
  `AccordionItem/useAccordionItem.ts`, and `AccordionHeader/useAccordionHeader.tsx`.
- Popover: `react-popover/library/src/components/Popover/usePopover.ts`,
  `Popover.types.ts`, and `PopoverTrigger/usePopoverTrigger.ts`.
- Tooltip: `react-tooltip/library/src/components/Tooltip/useTooltipBase.tsx`,
  `Tooltip.types.ts`, and `private/useTooltipTimeout.ts`.
- Overflow: `priority-overflow/src/overflowManager.ts`,
  `priority-overflow/src/priorityQueue.ts`, and
  `react-overflow/library/src/components/Overflow/useOverflow.ts`.
- Numeric controls: `react-slider/library/src/components/Slider/useSlider.ts`,
  `react-spinbutton/library/src/components/SpinButton/useSpinButton.tsx`, and
  `react-spinbutton/library/src/utils/precision.ts`.
- Rating: `react-rating/library/src/components/Rating/useRating.tsx`,
  `Rating/Rating.types.ts`, `RatingItem/useRatingItem.tsx`, and
  `RatingItem/useRatingItemStyles.styles.ts`; these define item generation,
  radio semantics, half-step fill, sizing, colors, hover and accessible labels.
- Card selection and focus: `react-card/library/src/components/Card/useCard.ts`,
  `Card/useCardSelectable.ts`, `Card/renderCard.tsx`, and
  `Card/useCardStyles.styles.ts`.
- List selection and navigation: `react-list/library/src/components/List/useList.ts`,
  `react-list/library/src/hooks/useListSelection.tsx`, and
  `react-list/library/src/utils/calculateListRole.ts`.
- Toolbar state and arrow navigation:
  `react-toolbar/library/src/components/Toolbar/useToolbar.ts` and
  `react-toolbar/library/src/components/Toolbar/Toolbar.cy.tsx`.
- Tabs: `react-tabs/library/src/components/TabList/useTabList.ts`,
  `Tab/useTab.ts`, and `TabList/TabList.types.ts`.
- Tree: `react-tree/library/src/hooks/useTreeNavigation.ts`,
  `hooks/useTreeNavigationBase.ts`, `TreeItem/useTreeItem.tsx`, and
  `Tree/useTree.ts`.
- Text inputs: `react-input/library/src/components/Input/useInput.ts`,
  `react-search/library/src/components/SearchBox/useSearchBox.tsx`,
  `react-textarea/library/src/components/Textarea/useTextarea.ts`, and
  `react-field/library/src/components/Field/useField.tsx`.
- Toast focus and lifecycle: `react-toast/library/src/components/ToastContainer/useToastContainer.ts`,
  `react-toast/library/src/components/Toaster/useToasterFocusManagement.ts`,
  and `react-toast/library/src/state/useToaster.ts`.

### Confirmed API and interaction details

- Badge's `useBadgeBase_unstable` renders its optional icon before/after the root children. The React size table defines 6, 10, 16, 20, 24, and 32 px heights for tiny through extra-large; medium/circular/filled/brand are the defaults. The GPUI Badge now follows these dimensions and supports an icon text or rich-view slot in either position.
- React Text's numeric sizes carry paired font-size and line-height tokens; its 17 preset components map fixed size/weight pairs, while `font` accepts base, monospace, and numeric families and `wrap` defaults true. The GPUI Text builder now maps the numeric scales and every preset, and exposes font family and wrapping options.
- React Avatar renders its icon slot only when there are no initials and no visible image, defaults that slot to `PersonRegular`, and composes name, badge and active/inactive state into its accessible name unless an explicit ARIA label is supplied. GPUI Avatar now accepts text or view icons, draws a fallback person mark behind the image layer, and mirrors the accessible-name composition/override; initials retain precedence.
- React `AvatarGroupPopover` sets `trapFocus`, opens the PopoverSurface with focus, composes a tooltip around the trigger, defaults to an icon below 24 px, and displays `+N` up to `99+`. The integrated GPUI AvatarGroup overflow focuses its surface, reports open changes, and dismisses on Escape, outside click, or focus leaving the trigger/surface. The standalone builder follows the upstream indicator, size, pie-layout, tooltip-derived accessible name and dialog/list surface sizing/semantics. Its `into_popover` view delegates controlled/uncontrolled state, surface focus, focus-out dismissal, Escape restoration and trap-focus to the GPUI Popover; plain `render` remains a stateless builder. A rendered hover tooltip, implicit context and arbitrary slots remain open.
- Slider is a scalar control in this revision. `react-slider/library/src/components/Slider/Slider.types.ts` exposes one `value`, one `defaultValue`, min/max/step, orientation and size; it has no range prop or second thumb. `useSlider.ts` and `useSliderState.tsx` compose a native range input with a visual rail and thumb, clamp controlled/uncontrolled values, and forward changes. The Rust view exposes a single native GPUI slider role and reports its orientation.
- SpinButton's `useSpinButton.tsx` keeps draft text separate from the current nullable number, supports a controlled formatted `displayValue`, commits draft text on blur, restores it on Escape, increments from typed drafts, clamps and rounds with the precision utilities (including explicit negative precision), and repeats mouse-held steps after 300 ms while accelerating toward an 80 ms interval. Increment/decrement buttons are removed from sequential tab order and have accessible labels. The Rust component now supports the nullable/display-value state, React-shaped change data, independent bounds/step, source sizes/appearances, precision rounding, blur commit, held-button repeat, and GPUI text input with UTF-16 selection, caret painting, pointer selection, and IME composition. `Field::configure` applies label/required/size/description state; GPUI's missing `aria-invalid` and browser-specific input attributes remain platform differences.
- Combobox's `useComboboxBaseState.ts` closes through root focus-out logic, while `useInputTriggerSlot.ts` commits or clears exact-match draft text only when the editable trigger blurs while collapsed. It also temporarily suppresses the active-descendant announcement while ArrowLeft/ArrowRight move the text cursor. `useComboboxExpandIconSlot.ts` supplies a separate keyboard-focusable trigger and hides it from tab order when a selected value is clearable. The Rust faceplate now keeps its list open during focus movement between the edit trigger and expand control, mirrors collapsed-input blur and horizontal-cursor active-descendant behavior, and accepts explicit Field label/required/size/description state through `Field::configure`. GPUI's native text handler now supplies UTF-16 range mapping, IME marked-text tracking, caret geometry and drag selection for the editable trigger.
- TagPicker's `useTagPicker.ts`, `useTagPickerInput.tsx`, and `useTagPickerList.ts` separate query editing, option selection, chip dismissal, and popup state. Both the integrated search field and standalone `TagPickerInput` builder use GPUI native text input with UTF-16 selection, IME marked text, painted caret/ranges, pointer selection, and composition-safe query updates. Its list now tracks the faceplate bounds and uses GPUI's anchored placement with viewport side switching; native portal behavior and React context/slot propagation remain open.
- Popover and Tooltip accept rich GPUI view content; Popover also accepts a rich trigger view. InfoButton and InfoLabel use rich note views. Tooltip visibility is exclusive per desktop app and a new tooltip opens immediately while another is visible. Popover, Tooltip, InfoLabel, Combobox, and TagPicker use measured trigger bounds with GPUI's anchored positioning. The framework switches the panel to the opposite anchor when it fits, then clamps overflow to the window; Popover and Tooltip now update arrow direction from measured placement after a flip. Tooltip pointer entry into its content cancels the pending hide, matching React's trigger-to-content hover bridge. Portal behavior remains a separate gap. Tooltip's React child-trigger slot and rich-content ARIA ID relationships remain open.
- React `ToastContainer` exposes each notification as a focusable list item, closes the focused notification with Delete, and `useToasterFocusManagement` pauses timers while focus is inside the toaster and moves between toast containers with ArrowUp/ArrowDown. React restores focus to the newest visible toast after a focused toast closes, or to the saved external element after its focus shortcut. GPUI now mirrors list-item focus, Delete dismissal, toaster-level timer pause/resume, arrow navigation and focus transfer to the newest remaining toast after a focused toast closes. Restoration to the pre-shortcut external focus target, limited-trap focus grouping, window-blur pausing and the separate live announcement region remain open.
- React Carousel's root is a region and does not turn arrow keys into page changes. Its CarouselNav is a tab list whose buttons are tabs; Tabster moves focus among them with horizontal arrows. React moves focus to the opposite navigation button when a click disables the currently focused endpoint button. It also passes `draggable` to Embla's drag watcher, while its default is false; Embla follows pointer displacement and configured slide/fade motion. The native carousel now uses region/tab semantics, transfers focus between nav tabs and away from newly unavailable endpoint buttons, and offers opt-in mouse drag displacement for the visible page, page changes after its drag threshold, and Slide/Fade page transitions that honor GPUI reduced-motion settings. A detailed page-change callback reports the page count and whether a change came from a click, drag, or autoplay. It still does not render neighboring pages on a continuous track; touch input, Embla spring physics/duration, whitespace containment, live announcements and direction-aware RTL remain open. GPUI 0.3 does not expose an `aria-disabled` setter for unavailable controls.
- React `PopoverTrigger` applies button keyboard behavior, and `PopoverSurface` defaults to `role="group"` and receives focus when the popover opens. With `trapFocus`, `usePopover.ts` closes only after focus was inside the trigger/content and then leaves; `closeOnScroll` uses document-level scroll-outside observation. GPUI now handles Enter/Space activation, configurable bare trigger views and surface role/name, mirrors the focus transition, updates the arrow from measured placement after a flip, and handles scroll events routed through its view tree, while document-wide scroll observation, hover close delay, and source `inline` portal behavior remain open.
- Menu, MenuButton, SplitButton, and TeachingPopover now use the same measured viewport-aware anchoring for their primary menu or teaching surface. Nested submenu positioning and portal mounting remain separate gaps.
- DatePicker now measures its input and anchors the calendar to it with viewport side switching, following the source's input-triggered calendar composition; native portal mounting and scroll-outside dismissal remain open.
- `InfoButton` now has its own GPUI view: text or rich-view note content; controlled/uncontrolled open state; size-derived popup size; overridable placement, popup size/appearance, and arrow; source-sized circular icon trigger with hover/pressed/selected/focus states; initial focus in the note, trigger restoration, and Escape/outside/focus-out closing. `InfoLabel` follows the source's 12/16/20 px trigger sizes, accepts rich-view content, and omits the trigger when info is empty. The React `inline` portal switch and arbitrary root/info/popover slot props are not yet represented, and GPUI does not expose the same native label/ARIA relationships.
- Breadcrumb, Overflow, and the menu-bearing action controls now anchor their overflow surfaces to the actual trigger bounds, matching the source positioner's target relationship instead of a fixed offset in the parent.
- TeachingPopover now performs initial focus, trigger-focus restoration, click-outside/Escape dismissal, and Tab/Shift+Tab wrapping across its close and step actions when `trapFocus` is enabled, matching the source's popover and modal keyboard contract for its built-in controls.
- `utils/Selection.types.ts` defines `onOptionSelect` with both the selected option's value/text and the resulting selected-values list; clearing emits undefined option fields and an empty selection. The native reducer now emits both forms; freeform commits and programmatic controlled-state updates keep their separate action paths.
- React Combobox uses a pointer-only `clearIcon` span with `aria-hidden="true"` and prevents its mousedown from moving focus. React Dropdown uses a distinct `Clear selection` button, includes it in tab order only while a value exists, and returns focus to the trigger after clearing. The native Dropdown now has that dedicated focusable button and focus restoration; GPUI 0.3.0 does not expose `aria-hidden`, so the pointer-only Combobox icon's exact accessibility treatment remains open.
- `useInputTriggerSlot.ts` retains a single selection while the typed text is a prefix of any available option, and clears it only when the input is empty or has no matching option. The native reducer follows that rule, including the case where the matching prefix belongs to a different option than the selected one.
- `useList_unstable` leaves an unconfigured List as a semantic, nonselectable list. A configured selection mode adds listbox selection state; the native builder now matches that default and reports the active row to accessibility while the listbox owns focus.
- `useSwatchPicker_unstable` defaults to row/radiogroup, keeps `focusMode="tab"` as ordinary per-button Tab stops, and enables circular arrow navigation only for `focusMode="arrow"`. Arrow movement changes focus; selection comes from button activation. The GPUI SwatchPicker now follows those defaults and separates navigation from selection, including focus transfer and disabled-item skipping. Its radio mode cannot currently expose React's `aria-checked` state through the GPUI 0.3 `Div` API; component child/context slots also remain open.
- `useToolbarSelectableState` stores checked values by group name. Toggle items add or remove a value, radio items replace the group's value, and Toolbar's circular arrow mover operates on both axes. The native Toolbar builder now supports controlled/default checked-value maps, transfers GPUI focus on arrow navigation, and applies source small/medium/large root padding with size inheritance for toggle/radio controls; separate composable toolbar slots still do not share this root state automatically.
- `useAccordion_unstable` only adds the arrow mover when the deprecated `navigation` prop is set, with linear or circular behavior and tabbable headers. The GPUI implementation now leaves each enabled header as a tab stop and transfers focus when the model chooses another header; keyboard focus behavior has compile coverage but has not been run through the native UI.
- `useAccordionHeaderBase_unstable` makes the sole open header noncollapsible but focusable, suppressing activation. The GPUI header now keeps that tab stop while blocking click/keyboard changes, and the disclosure reducer no longer emits a toggle callback when the open set does not change.
- `useTabListA11yBehavior_unstable` configures a circular arrow-navigation group with a default tab stop. The GPUI TabList now keeps the selected tab (or first enabled tab) as its Tab entry point, transfers actual focus for arrows and Home/End, and routes `selectTabOnFocus` through focus events. React's content-reserved-space slot and arbitrary child/context composition remain open.
- React TreeItem routes Enter through its click behavior, uses Space for selection only, and delegates tree movement through its navigation reducer. The GPUI Tree now transfers focus with its active row, skips disabled rows, lets Enter follow the item activation path, and keeps Space from expanding branches. Treegrid action navigation and nested React slot/context behavior remain open.
- React Checkbox and Switch call `useFieldControlProps_unstable` with native label/required support. The GPUI `CheckControl` now accepts explicit Field label, required/invalid state, size, and validation/help description for those controls; its ToggleButton path keeps the independent button contract.
- React RadioGroup shares value/name/disabled/required props through context to native radio inputs, and `useRadioGroupBase_unstable` merges `Field` control props into the group. The GPUI RadioGroup now exposes one Tab stop on the checked (or first enabled) item, transfers actual focus when its orientation-specific arrow handling changes selection, and accepts Field label/required/description state through `Field::configure`. Native input/form behavior and ARIA invalid/required state remain platform gaps.
- `useSplitButton_unstable` routes `icon`, `iconPosition`, `menuIcon`, shape, size, and appearance into its primary Button and MenuButton slots. Both GPUI menu-button builders now expose text or rich-view icon builders, before/after placement for the primary icon, a custom menu icon, and Fluent shape options. React's fully replaceable button slots and exact Fluent icon glyphs remain separate gaps.
- `utils/ComboboxBase.types.ts` defines `onActiveOptionChange` with previous and next option records. The native view maps active-option transitions to that data and keeps controlled display-value updates from resetting keyboard-active options, matching the source's separate `value` and active-descendant state.
- `useComboboxBaseState.ts` gives the first-render `defaultValue` precedence over selected-option text, while a controlled `value` always wins; that precedence is independent of JSX prop order. The Rust builders now retain initial values and resolve the same precedence after option-selection builders run.
- `react-input/.../Input/useInput.ts` delegates native props and `Field` label/required context to the input slot, then updates a controllable value from DOM `onChange`. `react-search/.../SearchBox/useSearchBox.tsx` composes that input, retains focus while clearing, and disables clearing for disabled/read-only inputs. `react-textarea/.../Textarea/useTextarea.ts` defaults `resize` to `none` and forwards the resize policy and native textarea props. The Rust text controls now use GPUI's input handler for OS text services and IME, map UTF-16 selection ranges to UTF-8 content, paint marked text/caret/selection, and preserve grapheme clusters for deletion. Textarea supports the source's none/horizontal/vertical/both resize policies; explicit Field label/required/size/description wiring is implemented, while `aria-invalid`, `aria-required` and browser-only slot props remain platform gaps.

This document is a traceability map, not evidence that every behavior in these
source packages has been implemented. Remaining work is listed in the
coverage table.
