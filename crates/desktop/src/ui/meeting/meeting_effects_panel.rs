use crate::{
    infrastructure::local::meeting_backgrounds::{
        CatalogUpdate, MeetingBackgroundOption, stream_catalog,
    },
    ui::{
        assets::fluent_icon,
        i18n::{Locale, tr},
        shared::StyledToolTip,
        theme::{Theme, ThemeVariant},
    },
};
use gpui::{
    Anchor, Bounds, Context, FocusHandle, FontWeight, InteractiveElement, MouseButton, ObjectFit,
    Pixels, Render, Task, Window, anchored, deferred, div, img, point, prelude::*, px, rgb,
};
use std::rc::Rc;

const SWITCH_WIDTH: f32 = 32.;
const SWITCH_HEIGHT: f32 = 18.;
const SWITCH_THUMB_SIZE: f32 = 12.;
const SWITCH_THUMB_INSET: f32 = 2.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CameraAdjustment {
    AutoFraming,
    AdjustBrightness,
    SoftFocus,
}

#[derive(Clone, PartialEq, Eq)]
pub enum MeetingEffectsAction {
    SelectBackground(String),
    ToggleAdjustment(CameraAdjustment),
    SetSoftFocusStrength(u8),
    LoadCustomBackground,
    ToggleExpanded,
    Close,
}

type ContextActionHandler = dyn for<'a> Fn(
    MeetingEffectsAction,
    &MeetingEffectsPanel,
    &mut Context<'a, MeetingEffectsPanel>,
);

pub struct MeetingEffectsPanel {
    pub theme: Theme,
    pub locale: Locale,
    pub visible: bool,
    pub camera_enabled: bool,
    pub selected_background: String,
    pub expanded: bool,
    pub auto_framing: bool,
    pub adjust_brightness: bool,
    pub soft_focus: bool,
    pub soft_focus_strength: u8,
    pub backgrounds: Vec<MeetingBackgroundOption>,
    pub backgrounds_loading: bool,
    pub backgrounds_unavailable: bool,
    pub last_action: Option<MeetingEffectsAction>,
    anchor_bounds: Option<Bounds<Pixels>>,
    catalog_synced: bool,
    catalog_task: Option<Task<()>>,
    action_handler: Option<Rc<dyn Fn(MeetingEffectsAction)>>,
    context_action_handler: Option<Rc<ContextActionHandler>>,
    focus_handle: Option<FocusHandle>,
    needs_focus: bool,
}

impl Default for MeetingEffectsPanel {
    fn default() -> Self {
        Self {
            theme: Theme::dark(),
            locale: Locale::PtBr,
            visible: false,
            camera_enabled: true,
            selected_background: "none".into(),
            expanded: false,
            auto_framing: false,
            adjust_brightness: false,
            soft_focus: false,
            soft_focus_strength: 50,
            backgrounds: Vec::new(),
            backgrounds_loading: false,
            backgrounds_unavailable: false,
            last_action: None,
            anchor_bounds: None,
            catalog_synced: false,
            catalog_task: None,
            action_handler: None,
            context_action_handler: None,
            focus_handle: None,
            needs_focus: false,
        }
    }
}

impl MeetingEffectsPanel {
    pub fn new(theme: Theme, locale: Locale) -> Self {
        Self {
            theme,
            locale,
            ..Self::default()
        }
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        handler: impl Fn(MeetingEffectsAction) + 'static,
    ) -> Self {
        let mut view = Self::new(theme, locale);
        view.action_handler = Some(Rc::new(handler));
        view
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(MeetingEffectsAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    pub fn set_context_action_handler(
        &mut self,
        handler: impl for<'a> Fn(MeetingEffectsAction, &Self, &mut Context<'a, Self>) + 'static,
    ) {
        self.context_action_handler = Some(Rc::new(handler));
    }

    pub fn open(&mut self) {
        self.visible = true;
        self.last_action = None;
        self.needs_focus = true;
    }

    pub fn set_camera_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.camera_enabled == enabled {
            return;
        }
        self.camera_enabled = enabled;
        if enabled && self.visible {
            self.ensure_backgrounds_loaded(cx);
        }
        cx.notify();
    }

    pub fn open_anchored(&mut self, anchor_bounds: Option<Bounds<Pixels>>, cx: &mut Context<Self>) {
        self.anchor_bounds = anchor_bounds;
        self.expanded = false;
        self.open();
        if self.camera_enabled {
            self.ensure_backgrounds_loaded(cx);
        }
        cx.notify();
    }

    pub fn ensure_backgrounds_loaded(&mut self, cx: &mut Context<Self>) {
        if self.catalog_synced || self.backgrounds_loading {
            return;
        }
        self.backgrounds_loading = true;
        self.backgrounds_unavailable = false;
        self.catalog_task = Some(cx.spawn(async move |panel, cx| {
            let (updates, mut receiver) = tokio::sync::mpsc::channel(8);
            let request = crate::app_backend::runtime_handle().spawn(stream_catalog(updates));
            let mut batch = Vec::with_capacity(8);
            while receiver.recv_many(&mut batch, 8).await != 0 {
                let updated = panel.update(cx, |this, cx| {
                    for update in batch.drain(..) {
                        match update {
                            CatalogUpdate::Catalog(items) => this.backgrounds = items,
                            CatalogUpdate::Thumbnail { id, path } => {
                                if let Some(item) =
                                    this.backgrounds.iter_mut().find(|item| item.id == id)
                                {
                                    item.thumbnail_path = Some(path);
                                }
                            }
                        }
                    }
                    if this.visible {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
            let complete = matches!(request.await, Ok(Ok(())));
            let _ = panel.update(cx, |this, cx| {
                this.backgrounds_loading = false;
                this.backgrounds_unavailable = this.backgrounds.is_empty();
                this.catalog_synced = complete
                    && this
                        .backgrounds
                        .iter()
                        .all(|item| item.thumbnail_path.is_some());
                cx.notify();
            });
        }));
    }

    pub fn set_effects_state(
        &mut self,
        selected_background: impl Into<String>,
        expanded: bool,
        auto_framing: bool,
        adjust_brightness: bool,
        soft_focus: bool,
        soft_focus_strength: u8,
    ) {
        self.selected_background = selected_background.into();
        self.expanded = expanded;
        self.auto_framing = auto_framing;
        self.adjust_brightness = adjust_brightness;
        self.soft_focus = soft_focus;
        self.soft_focus_strength = soft_focus_strength.min(100);
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.expanded = false;
        self.dispatch(MeetingEffectsAction::Close, cx);
    }

    fn select_background(&mut self, choice: String, close: bool, cx: &mut Context<Self>) {
        self.selected_background = choice.clone();
        if close {
            self.visible = false;
            self.expanded = false;
        }
        self.dispatch(MeetingEffectsAction::SelectBackground(choice), cx);
    }

    fn toggle(&mut self, setting: CameraAdjustment, cx: &mut Context<Self>) {
        match setting {
            CameraAdjustment::AutoFraming => self.auto_framing = !self.auto_framing,
            CameraAdjustment::AdjustBrightness => self.adjust_brightness = !self.adjust_brightness,
            CameraAdjustment::SoftFocus => self.soft_focus = !self.soft_focus,
        }
        self.dispatch(MeetingEffectsAction::ToggleAdjustment(setting), cx);
    }

    fn dispatch(&mut self, action: MeetingEffectsAction, cx: &mut Context<Self>) {
        self.last_action = Some(action.clone());
        if let Some(handler) = self.action_handler.clone() {
            handler(action.clone());
        }
        if let Some(handler) = self.context_action_handler.clone() {
            handler(action, self, cx);
        }
        cx.notify();
    }
}

impl Render for MeetingEffectsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope(
            "ui.meeting.meeting_effects_panel.MeetingEffectsPanel",
        );
        if !self.visible {
            return div().size_0();
        }
        let focus = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if self.needs_focus {
            window.focus(&focus, cx);
            self.needs_focus = false;
        }

        let content = if self.expanded {
            self.render_drawer(window, cx).into_any_element()
        } else {
            self.render_popover(window, cx).into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_panel(cx);
                    cx.stop_propagation();
                }
            }))
            .child(content)
    }
}

impl MeetingEffectsPanel {
    pub(crate) fn dismiss_modal(&mut self, cx: &mut Context<Self>) {
        self.close_panel(cx);
    }

    fn render_popover(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let popover_width = (window.bounds().size.width - px(32.)).min(px(360.));
        let max_height = (window.bounds().size.height - px(32.)).max(px(240.));

        let mut grid_cards: Vec<gpui::AnyElement> = Vec::new();
        grid_cards.push(
            self.popover_icon_card(
                "none",
                "PersonRegular",
                tr(self.locale, "meeting.backgroundNone", "Nenhum").to_string(),
                false,
                cx,
            )
            .into_any_element(),
        );
        grid_cards.push(
            self.popover_icon_card(
                "blur",
                "SparkleRegular",
                tr(self.locale, "meeting.backgroundBlur", "Borrar").to_string(),
                true,
                cx,
            )
            .into_any_element(),
        );
        for background in self.backgrounds.iter().take(4) {
            grid_cards.push(
                self.popover_background_card(background, cx)
                    .into_any_element(),
            );
        }
        grid_cards.push(self.popover_upload_card(cx).into_any_element());

        let mut row_elements: Vec<gpui::AnyElement> = Vec::new();
        let mut iter = grid_cards.into_iter();
        loop {
            let first = iter.next();
            let Some(c1) = first else { break };
            let c2 = iter.next();
            let c3 = iter.next();
            row_elements.push(
                div()
                    .w_full()
                    .flex()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(c1))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .when_some(c2, |el, card| el.child(card)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .when_some(c3, |el, card| el.child(card)),
                    )
                    .into_any_element(),
            );
        }

        let card = if !self.camera_enabled {
            div()
                .id("meeting-effects-popover")
                .w(popover_width)
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                .bg(rgb(t.color_rgb("meetingPrejoinMenuBackground")))
                .shadow(crate::ui::shared::floating_surface_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .w_full()
                        .px(px(16.))
                        .pt(px(10.))
                        .border_b_1()
                        .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(
                            div()
                                .pb(px(10.))
                                .border_b_2()
                                .border_color(rgb(t.brand_bright))
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text))
                                .child(tr(
                                    self.locale,
                                    "meeting.videoEffectsTab",
                                    "Efeitos de vídeo",
                                )),
                        ),
                )
                .child(
                    div()
                        .id("meeting-effects-camera-off-notice")
                        .w_full()
                        .min_h(px(156.))
                        .px(px(24.))
                        .py(px(32.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_center()
                        .text_size(px(13.))
                        .text_color(rgb(t.text))
                        .child(tr(
                            self.locale,
                            "meeting.effectsRequireCamera",
                            "Para habilitar os efeitos de vídeo, ligue a câmera",
                        )),
                )
        } else {
            div()
                .id("meeting-effects-popover")
                .w(popover_width)
                .max_h(max_height)
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(12.))
                .overflow_y_scroll()
                .rounded(px(12.))
                .border_1()
                .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                .bg(rgb(t.color_rgb("meetingPrejoinMenuBackground")))
                .shadow(crate::ui::shared::floating_surface_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text))
                                .child(tr(
                                    self.locale,
                                    "meeting.backgroundPickerTitle",
                                    "Planos de fundo",
                                )),
                        )
                        .when(self.backgrounds_loading, |header| {
                            header.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(t.muted))
                                    .child(tr(
                                        self.locale,
                                        "meeting.backgroundLoading",
                                        "Carregando fundos…",
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(row_elements),
                )
                .when(
                    self.backgrounds_unavailable && self.backgrounds.is_empty(),
                    |container| {
                        container.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(t.muted))
                                .child(tr(
                                    self.locale,
                                    "meeting.backgroundUnavailable",
                                    "Não foi possível carregar os fundos. Você ainda pode usar o desfoque ou uma imagem do seu dispositivo.",
                                )),
                        )
                    },
                )
                .child(
                    div()
                        .id("meeting-effects-see-more")
                        .w_full()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                        .bg(rgb(t.color_rgb("meetingPrejoinPanelBackground")))
                        .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
                        .active(|style| style.bg(rgb(t.color_rgb("meetingPrejoinControlPressed"))))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(t.brand_bright))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.expanded = true;
                                this.ensure_backgrounds_loaded(cx);
                                this.dispatch(MeetingEffectsAction::ToggleExpanded, cx);
                            }),
                        )
                        .child(tr(
                            self.locale,
                            "meeting.backgroundSeeMore",
                            "Ver mais",
                        )),
                )
        };

        let positioned = if let Some(anchor) = self.anchor_bounds {
            deferred(
                anchored()
                    .attach(anchor, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(6.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
            .into_any_element()
        } else {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(card)
                .into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .bg(t.color("hitTestTransparent"))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_panel(cx);
                }),
            )
            .child(positioned)
    }

    fn popover_icon_card(
        &self,
        key: &'static str,
        icon: &'static str,
        label: String,
        accent_icon: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let selected = self.selected_background == key;
        let icon_tone = if accent_icon {
            "brand"
        } else if t.is_dark {
            "muted"
        } else {
            "light"
        };
        let key_owned = key.to_owned();
        div()
            .id(gpui::SharedString::from(format!(
                "effects-popover-card-{key}"
            )))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.))
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected {
                t.brand_bright
            } else {
                t.color_rgb("meetingPrejoinMenuBorder")
            }))
            .bg(rgb(if selected {
                t.color_rgb("brandWash")
            } else {
                t.color_rgb("meetingPrejoinPanelBackground")
            }))
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select_background(key_owned.clone(), true, cx);
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(54.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgb(t.color_rgb("meetingPrejoinMenuSelected")))
                    .child(fluent_icon(icon, icon_tone, 18.)),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(11.))
                    .text_color(rgb(t.text))
                    .truncate()
                    .child(label),
            )
    }

    fn popover_upload_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let selected = self.selected_background == "custom";
        let icon_tone = if t.is_dark { "muted" } else { "light" };
        div()
            .id("effects-popover-upload")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.))
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected {
                t.brand_bright
            } else {
                t.color_rgb("meetingPrejoinMenuBorder")
            }))
            .bg(rgb(if selected {
                t.color_rgb("brandWash")
            } else {
                t.color_rgb("meetingPrejoinPanelBackground")
            }))
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.selected_background = "custom".into();
                    this.visible = false;
                    this.expanded = false;
                    this.dispatch(MeetingEffectsAction::LoadCustomBackground, cx);
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(54.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(rgb(t.color_rgb("meetingPrejoinMenuSelected")))
                    .child(fluent_icon("ImageAddRegular", icon_tone, 18.)),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(11.))
                    .text_color(rgb(t.text))
                    .truncate()
                    .child(tr(
                        self.locale,
                        "meeting.backgroundUpload",
                        "Adicionar imagem",
                    )),
            )
    }

    fn popover_background_card(
        &self,
        background: &MeetingBackgroundOption,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let id = background.id.clone();
        let name = background.name.clone();
        let tooltip_name = name.clone();
        let selected = self.selected_background == id;
        let thumb_path = background.thumbnail_path.clone();

        div()
            .id(gpui::SharedString::from(format!("effects-popover-bg-{id}")))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.))
            .p(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected {
                t.brand_bright
            } else {
                t.color_rgb("meetingPrejoinMenuBorder")
            }))
            .bg(rgb(if selected {
                t.color_rgb("brandWash")
            } else {
                t.color_rgb("meetingPrejoinPanelBackground")
            }))
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
            .cursor_pointer()
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(t, tooltip_name.clone()))
                    .into()
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select_background(id.clone(), true, cx);
                }),
            )
            .child(self.thumbnail_box(thumb_path, selected, 54., 18.))
            .child(
                div()
                    .w_full()
                    .text_size(px(11.))
                    .text_color(rgb(t.text))
                    .truncate()
                    .child(name),
            )
    }

    fn render_drawer(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let drawer_width = window.bounds().size.width.min(px(420.));

        let mut grid_rows: Vec<gpui::AnyElement> = Vec::new();
        for pair in self.backgrounds.chunks(2) {
            let left = self.drawer_background_card(&pair[0], cx).into_any_element();
            let right = pair
                .get(1)
                .map(|bg| self.drawer_background_card(bg, cx).into_any_element());
            grid_rows.push(
                div()
                    .w_full()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().min_w(px(0.)).child(left))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .when_some(right, |el, card| el.child(card)),
                    )
                    .into_any_element(),
            );
        }

        div()
            .absolute()
            .inset_0()
            .bg(crate::ui::shared::modal_backdrop_color(t))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_panel(cx);
                }),
            )
            .child(
                div()
                    .id("meeting-effects-drawer")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(drawer_width)
                    .flex()
                    .flex_col()
                    .border_l_1()
                    .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                    .bg(crate::ui::shared::modal_surface_color(t))
                    .shadow(crate::ui::shared::modal_shadow(t))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .gap(px(12.))
                            .px(px(20.))
                            .py(px(16.))
                            .border_b_1()
                            .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                            .child(
                                div()
                                    .size(px(36.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .bg(rgb(t.color_rgb("brandWash")))
                                    .child(fluent_icon("SparkleRegular", "brand", 17.)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text))
                                            .child(tr(
                                                self.locale,
                                                "meeting.backgroundPickerTitle",
                                                "Planos de fundo",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(t.muted))
                                            .child(tr(
                                                self.locale,
                                                "meeting.backgroundHint",
                                                "Escolha o que as outras pessoas verão quando você entrar.",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("meeting-effects-drawer-close")
                                    .size(px(32.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .hover(|style| {
                                        style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover")))
                                    })
                                    .cursor_pointer()
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.close_panel(cx);
                                        }),
                                    )
                                    .child(fluent_icon(
                                        "DismissRegular",
                                        if t.is_dark { "muted" } else { "light" },
                                        16.,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("meeting-effects-drawer-scroll")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(8.))
                                    .child(self.drawer_quick_button(
                                        "none",
                                        "PersonRegular",
                                        tr(self.locale, "meeting.backgroundNone", "Nenhum")
                                            .to_string(),
                                        cx,
                                    ))
                                    .child(self.drawer_quick_button(
                                        "blur",
                                        "SparkleRegular",
                                        tr(self.locale, "meeting.backgroundBlur", "Borrar")
                                            .to_string(),
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .p(px(12.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                                    .bg(rgb(t.color_rgb("meetingPrejoinPanelBackground")))
                                    .child(
                                        div()
                                            .pb(px(8.))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(t.text))
                                            .child(tr(
                                                self.locale,
                                                "meeting.cameraAdjustmentsTitle",
                                                "Ajustes de câmera",
                                            )),
                                    )
                                    .child(self.toggle_row(
                                        "meeting.autoFraming",
                                        "Enquadramento automático",
                                        CameraAdjustment::AutoFraming,
                                        self.auto_framing,
                                        false,
                                        cx,
                                    ))
                                    .child(self.toggle_row(
                                        "meeting.adjustBrightness",
                                        "Ajustar brilho",
                                        CameraAdjustment::AdjustBrightness,
                                        self.adjust_brightness,
                                        true,
                                        cx,
                                    ))
                                    .child(self.toggle_row(
                                        "meeting.softFocus",
                                        "Foco suave",
                                        CameraAdjustment::SoftFocus,
                                        self.soft_focus,
                                        true,
                                        cx,
                                    ))
                                    .when(self.soft_focus, |section| {
                                        section.child(
                                            div()
                                                .pt(px(10.))
                                                .flex()
                                                .items_center()
                                                .gap(px(10.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(t.muted))
                                                        .child(tr(
                                                            self.locale,
                                                            "meeting.softFocusStrength",
                                                            "Intensidade do foco suave",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .children((0..=100).map(|step| {
                                                            let value = step;
                                                            let enabled =
                                                                value <= self.soft_focus_strength as usize;
                                                            div()
                                                                .flex_1()
                                                                .h(px(6.))
                                                                .rounded_full()
                                                                .bg(rgb(if enabled {
                                                                    t.brand_bright
                                                                } else {
                                                                    t.color_rgb("meetingPrejoinMenuSelected")
                                                                }))
                                                                .cursor_pointer()
                                                                .on_mouse_up(
                                                                    MouseButton::Left,
                                                                    cx.listener(move |this, _, _, cx| {
                                                                        this.soft_focus_strength = value as u8;
                                                                        this.dispatch(
                                                                            MeetingEffectsAction::SetSoftFocusStrength(value as u8),
                                                                            cx,
                                                                        );
                                                                    }),
                                                                )
                                                                .on_mouse_move(cx.listener(
                                                                    move |this, event: &gpui::MouseMoveEvent, _, cx| {
                                                                        if event.pressed_button == Some(MouseButton::Left)
                                                                            && this.soft_focus_strength != value as u8
                                                                        {
                                                                            this.soft_focus_strength = value as u8;
                                                                            this.dispatch(
                                                                                MeetingEffectsAction::SetSoftFocusStrength(value as u8),
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(32.))
                                                        .text_size(px(11.))
                                                        .text_color(rgb(t.muted))
                                                        .child(format!(
                                                            "{}%",
                                                            self.soft_focus_strength
                                                        )),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.muted))
                                    .child(
                                        tr(
                                            self.locale,
                                            "meeting.backgroundImages",
                                            "Fundos disponíveis",
                                        )
                                        .to_uppercase(),
                                    ),
                            )
                            .when(
                                self.backgrounds_loading && self.backgrounds.is_empty(),
                                |body| {
                                    body.child(
                                        div()
                                            .p(px(12.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                                            .text_size(px(12.))
                                            .text_color(rgb(t.muted))
                                            .child(tr(
                                                self.locale,
                                                "meeting.backgroundLoading",
                                                "Carregando fundos…",
                                            )),
                                    )
                                },
                            )
                            .when(
                                self.backgrounds_unavailable && self.backgrounds.is_empty(),
                                |body| {
                                    body.child(
                                        div()
                                            .p(px(12.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                                            .text_size(px(12.))
                                            .text_color(rgb(t.muted))
                                            .child(tr(
                                                self.locale,
                                                "meeting.backgroundUnavailable",
                                                "Não foi possível carregar os fundos. Você ainda pode usar o desfoque ou uma imagem do seu dispositivo.",
                                            )),
                                    )
                                },
                            )
                            .when(!grid_rows.is_empty(), |body| {
                                body.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(12.))
                                        .children(grid_rows),
                                )
                            })
                            .child(
                                div()
                                    .id("meeting-effects-drawer-upload")
                                    .w_full()
                                    .h(px(42.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                                    .bg(rgb(t.color_rgb("meetingPrejoinPanelBackground")))
                                    .hover(|style| {
                                        style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover")))
                                    })
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.selected_background = "custom".into();
                                            this.visible = false;
                                            this.expanded = false;
                                            this.dispatch(
                                                MeetingEffectsAction::LoadCustomBackground,
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(fluent_icon(
                                        "ImageAddRegular",
                                        if t.is_dark { "muted" } else { "light" },
                                        16.,
                                    ))
                                    .child(tr(
                                        self.locale,
                                        "meeting.backgroundUpload",
                                        "Adicionar imagem",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .p(px(16.))
                            .border_t_1()
                            .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                            .child(
                                div()
                                    .id("meeting-effects-drawer-cancel")
                                    .w_full()
                                    .h(px(40.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
                                    .bg(rgb(t.color_rgb("meetingPrejoinPanelBackground")))
                                    .hover(|style| {
                                        style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover")))
                                    })
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(t.text))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.close_panel(cx);
                                        }),
                                    )
                                    .child(tr(self.locale, "meeting.cancel", "Cancelar")),
                            ),
                    ),
            )
    }

    fn drawer_quick_button(
        &self,
        key: &'static str,
        icon: &'static str,
        label: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let selected = self.selected_background == key;
        let key_owned = key.to_owned();
        let icon_tone = if selected {
            "brand"
        } else if t.is_dark {
            "muted"
        } else {
            "light"
        };
        div()
            .id(gpui::SharedString::from(format!(
                "effects-drawer-quick-{key}"
            )))
            .flex_1()
            .h(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected {
                t.brand_bright
            } else {
                t.color_rgb("meetingPrejoinMenuBorder")
            }))
            .bg(rgb(if selected {
                t.color_rgb("brandWash")
            } else {
                t.color_rgb("meetingPrejoinPanelBackground")
            }))
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if selected { t.brand_bright } else { t.text }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select_background(key_owned.clone(), true, cx);
                }),
            )
            .child(fluent_icon(icon, icon_tone, 15.))
            .child(label)
    }

    fn drawer_background_card(
        &self,
        background: &MeetingBackgroundOption,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let id = background.id.clone();
        let name = background.name.clone();
        let tooltip_name = name.clone();
        let selected = self.selected_background == id;
        let thumb_path = background.thumbnail_path.clone();

        div()
            .id(gpui::SharedString::from(format!("effects-drawer-bg-{id}")))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected {
                t.brand_bright
            } else {
                t.color_rgb("meetingPrejoinMenuBorder")
            }))
            .bg(rgb(t.color_rgb("meetingPrejoinPanelBackground")))
            .hover(|style| style.bg(rgb(t.color_rgb("meetingPrejoinMenuHover"))))
            .cursor_pointer()
            .tooltip(move |_, cx| {
                cx.new(|_| StyledToolTip::new(t, tooltip_name.clone()))
                    .into()
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.select_background(id.clone(), true, cx);
                }),
            )
            .child(self.thumbnail_box(thumb_path, selected, 96., 20.))
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .text_color(rgb(t.text))
                    .truncate()
                    .child(name),
            )
    }

    fn thumbnail_box(
        &self,
        thumb_path: Option<std::path::PathBuf>,
        selected: bool,
        height: f32,
        check_size: f32,
    ) -> impl IntoElement {
        let t = self.theme;
        let placeholder_tone = if t.is_dark { "muted" } else { "light" };
        let check_tone = if t.variant == ThemeVariant::HighContrast && !t.is_dark {
            "dark"
        } else {
            "light"
        };
        div()
            .relative()
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .rounded(px(6.))
            .bg(rgb(t.color_rgb("meetingPrejoinMenuSelected")))
            .when_some(thumb_path, |box_div, path| {
                box_div.child(img(path).size_full().object_fit(ObjectFit::Cover))
            })
            .when_else(
                selected,
                |box_div| {
                    box_div.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(t.color("overlayModal"))
                            .child(
                                div()
                                    .size(px(check_size + 4.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(rgb(t.brand))
                                    .child(fluent_icon(
                                        "CheckmarkRegular",
                                        check_tone,
                                        check_size - 4.,
                                    )),
                            ),
                    )
                },
                |box_div| {
                    box_div.when(false, |el| {
                        el.child(fluent_icon("ImageRegular", placeholder_tone, 18.))
                    })
                },
            )
    }

    fn toggle_row(
        &self,
        key: &'static str,
        fallback: &'static str,
        setting: CameraAdjustment,
        enabled: bool,
        top_border: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let thumb_offset = if enabled {
            SWITCH_WIDTH - SWITCH_THUMB_SIZE - SWITCH_THUMB_INSET * 2.
        } else {
            0.
        };
        div()
            .w_full()
            .min_h(px(36.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(6.))
            .when(top_border, |row| {
                row.border_t_1()
                    .border_color(rgb(t.color_rgb("meetingPrejoinMenuBorder")))
            })
            .cursor_pointer()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.toggle(setting, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(rgb(t.text))
                    .child(tr(self.locale, key, fallback)),
            )
            .child(
                div()
                    .w(px(SWITCH_WIDTH))
                    .h(px(SWITCH_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .p(px(SWITCH_THUMB_INSET))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if enabled {
                        t.brand_bright
                    } else {
                        t.color_rgb("meetingPrejoinSwitchBorder")
                    }))
                    .bg(rgb(if enabled {
                        t.brand_bright
                    } else {
                        t.color_rgb("meetingPrejoinSwitchBackground")
                    }))
                    .child(
                        div()
                            .size(px(SWITCH_THUMB_SIZE))
                            .ml(px(thumb_offset))
                            .rounded_full()
                            .bg(rgb(if enabled {
                                t.color_rgb("textOnAccent")
                            } else {
                                t.muted
                            })),
                    ),
            )
    }
}
