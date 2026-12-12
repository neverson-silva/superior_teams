use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use super::{
    AudioMode, CameraPreviewState, MediaDevice, MeetingCompanionAction, MeetingCompanionSelection,
    MeetingEffectsAction, MeetingEffectsPanel, MeetingLive, MeetingLiveAction, MeetingNetworkStats,
    MeetingParticipant, MeetingPrejoin, MeetingPrejoinAction,
};
use crate::ui::i18n::Locale;
use crate::ui::theme::Theme;
use crate::ui::windowing::{WindowChromePolicy, WindowResizeHandlesView};
use gpui::{
    Animation, AnimationExt, Context, Entity, Render, RenderImage, Window, div, prelude::*,
};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeetingScreen {
    Prejoin,
    CompanionSelection,
    Live,
}

#[derive(Clone)]
pub enum MeetingViewAction {
    Prejoin(MeetingPrejoinAction),
    Companion(MeetingCompanionAction),
    Live(MeetingLiveAction),
}

pub struct MeetingView {
    pub screen: MeetingScreen,
    prejoin: Entity<MeetingPrejoin>,
    companion: Entity<MeetingCompanionSelection>,
    live: Entity<MeetingLive>,
    effects_panel: Entity<MeetingEffectsPanel>,
    resize_handles: Entity<WindowResizeHandlesView>,
    shared_background: Rc<RefCell<String>>,
    screen_state: Rc<Cell<MeetingScreen>>,
    live_entry_generation: u64,
    invite_on_join: bool,
    action_handler: Option<Rc<dyn Fn(MeetingViewAction)>>,
}

impl MeetingView {
    pub fn new(theme: Theme, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self::build(theme, locale, None, cx)
    }

    pub fn with_action_handler(
        theme: Theme,
        locale: Locale,
        cx: &mut Context<Self>,
        handler: impl Fn(MeetingViewAction) + 'static,
    ) -> Self {
        Self::build(theme, locale, Some(Rc::new(handler)), cx)
    }

    fn build(
        theme: Theme,
        locale: Locale,
        handler: Option<Rc<dyn Fn(MeetingViewAction)>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let prejoin_handler = handler.clone();
        let prejoin = cx.new(|_| {
            let mut view = MeetingPrejoin::new(theme, locale);
            if let Some(handler) = prejoin_handler {
                view.set_action_handler(move |action| handler(MeetingViewAction::Prejoin(action)));
            }
            view
        });
        #[cfg(target_os = "macos")]
        {
            let prejoin = prejoin.downgrade();
            cx.spawn(async move |_, cx| {
                let action = cx
                    .background_executor()
                    .spawn(async { crate::ui::navigation::mac_titlebar_double_click_action() })
                    .await;
                let _ = prejoin.update(cx, |view, cx| {
                    view.set_mac_titlebar_double_click_action(action, cx)
                });
            })
            .detach();
        }
        let companion_handler = handler.clone();
        let companion = cx.new(|_| {
            let mut view = MeetingCompanionSelection::new(theme, locale);
            if let Some(handler) = companion_handler {
                view.set_action_handler(move |action| {
                    handler(MeetingViewAction::Companion(action))
                });
            }
            view
        });
        #[cfg(target_os = "macos")]
        {
            let companion = companion.downgrade();
            cx.spawn(async move |_, cx| {
                let action = cx
                    .background_executor()
                    .spawn(async { crate::ui::navigation::mac_titlebar_double_click_action() })
                    .await;
                let _ = companion.update(cx, |view, cx| {
                    view.set_mac_titlebar_double_click_action(action, cx)
                });
            })
            .detach();
        }
        let live_handler = handler.clone();
        let live = cx.new(|_| {
            let mut view = MeetingLive::new(theme, locale);
            if let Some(handler) = live_handler {
                view.set_action_handler(move |action| handler(MeetingViewAction::Live(action)));
            }
            view
        });
        #[cfg(target_os = "macos")]
        {
            let live = live.downgrade();
            cx.spawn(async move |_, cx| {
                let action = cx
                    .background_executor()
                    .spawn(async { crate::ui::navigation::mac_titlebar_double_click_action() })
                    .await;
                let _ = live.update(cx, |view, cx| {
                    view.set_mac_titlebar_double_click_action(action, cx)
                });
            })
            .detach();
        }
        let effects_panel = cx.new(|_| MeetingEffectsPanel::new(theme, locale));
        let resize_handles = cx.new(|_| {
            WindowResizeHandlesView::new(WindowChromePolicy::current().needs_resize_handles)
        });
        prejoin.update(cx, {
            let effects_panel = effects_panel.clone();
            move |view, _| view.set_effects_panel(effects_panel)
        });
        live.update(cx, {
            let effects_panel = effects_panel.clone();
            move |view, _| view.set_effects_panel(effects_panel)
        });

        let mut view = Self {
            screen: MeetingScreen::Prejoin,
            prejoin,
            companion,
            live,
            effects_panel,
            resize_handles,
            shared_background: Rc::new(RefCell::new("none".into())),
            screen_state: Rc::new(Cell::new(MeetingScreen::Prejoin)),
            live_entry_generation: 0,
            invite_on_join: false,
            action_handler: handler,
        };
        view.wire_effects_panel_handler(cx);
        view
    }

    pub fn show_live(&mut self, cx: &mut Context<Self>) {
        self.screen = MeetingScreen::Live;
        self.screen_state.set(MeetingScreen::Live);
        self.live_entry_generation = self.live_entry_generation.wrapping_add(1);
        // Preserve effects selected in prejoin (blur, background, camera adjustments)
        // when transitioning into the live meeting; only close the popover.
        self.effects_panel.update(cx, |panel, cx| {
            panel.visible = false;
            cx.notify();
        });
        let (camera_on, camera_label, microphone_label, speaker_label) =
            self.prejoin.read_with(cx, |view, _| {
                let selected_label = |devices: &[MediaDevice], selected: usize, fallback: &str| {
                    devices
                        .get(selected)
                        .map(|device| device.description.clone())
                        .filter(|description| !description.trim().is_empty())
                        .unwrap_or_else(|| fallback.to_owned())
                };
                (
                    view.camera_on,
                    selected_label(&view.camera_devices, view.selected_camera, "Câmera padrão"),
                    selected_label(
                        &view.microphone_devices,
                        view.selected_microphone,
                        "Microfone padrão",
                    ),
                    selected_label(
                        &view.speaker_devices,
                        view.selected_speaker,
                        "Alto-falante padrão",
                    ),
                )
            });
        let open_invite = std::mem::take(&mut self.invite_on_join);
        self.prejoin.update(cx, |view, cx| {
            view.visible = false;
            view.camera_preview_image = None;
            cx.notify();
        });
        self.live.update(cx, |view, cx| {
            view.begin_window_entry(camera_on, cx);
            view.set_device_labels(camera_label, microphone_label, speaker_label);
            if open_invite {
                view.open_invite_dialog(cx);
            }
            cx.notify();
        });
        cx.notify();
    }

    pub fn reset_effects(&self, cx: &mut Context<Self>) {
        *self.shared_background.borrow_mut() = "none".into();
        self.prejoin.update(cx, |view, cx| {
            view.background_choice = "none".into();
            cx.notify();
        });
        self.live.update(cx, |view, cx| {
            view.background_choice = "none".into();
            cx.notify();
        });
        self.effects_panel.update(cx, |panel, cx| {
            panel.visible = false;
            panel.selected_background = "none".into();
            panel.expanded = false;
            panel.auto_framing = false;
            panel.adjust_brightness = false;
            panel.soft_focus = false;
            panel.soft_focus_strength = 35;
            panel.last_action = None;
            cx.notify();
        });
    }

    pub fn show_prejoin(&mut self, cx: &mut Context<Self>) {
        self.screen = MeetingScreen::Prejoin;
        self.screen_state.set(MeetingScreen::Prejoin);
        self.live.update(cx, |view, cx| {
            view.set_visible(false, cx);
            view.close_screen_source_picker();
            cx.notify();
        });
        self.prejoin.update(cx, |view, cx| {
            view.visible = true;
            cx.notify();
        });
        cx.notify();
    }

    pub fn show_companion_selection(&mut self, cx: &mut Context<Self>) {
        self.screen = MeetingScreen::CompanionSelection;
        self.screen_state.set(MeetingScreen::CompanionSelection);
        self.prejoin.update(cx, |view, cx| {
            view.visible = false;
            cx.notify();
        });
        self.live.update(cx, |view, cx| {
            view.set_visible(false, cx);
            view.close_screen_source_picker();
            cx.notify();
        });
        self.effects_panel.update(cx, |panel, cx| {
            panel.visible = false;
            cx.notify();
        });
        cx.notify();
    }

    pub fn prejoin(&self) -> Entity<MeetingPrejoin> {
        self.prejoin.clone()
    }
    pub fn live(&self) -> Entity<MeetingLive> {
        self.live.clone()
    }
    pub fn effects_panel(&self) -> Entity<MeetingEffectsPanel> {
        self.effects_panel.clone()
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale, cx: &mut Context<Self>) {
        if self.prejoin.read(cx).theme == theme && self.prejoin.read(cx).locale == locale {
            return;
        }
        self.prejoin.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.live.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.companion.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
        self.effects_panel.update(cx, |view, cx| {
            view.theme = theme;
            view.locale = locale;
            cx.notify();
        });
    }

    pub fn set_prejoin_authenticated_user(
        &self,
        cx: &mut Context<Self>,
        id: String,
        name: String,
        photo: String,
    ) {
        let live_id = id.clone();
        let live_name = name.clone();
        let live_photo = photo.clone();
        let companion_name = name.clone();
        let companion_photo = photo.clone();
        self.prejoin.update(cx, move |view, cx| {
            view.set_authenticated_user(name, &photo, cx);
        });
        self.companion.update(cx, move |view, cx| {
            view.set_authenticated_user(companion_name, &companion_photo, cx);
        });
        self.live.update(cx, move |view, cx| {
            view.set_authenticated_user(live_id, live_name, &live_photo, cx);
        });
    }

    fn wire_effects_panel_handler(&mut self, cx: &mut Context<Self>) {
        let prejoin = self.prejoin.downgrade();
        let live = self.live.downgrade();
        let shared_background = self.shared_background.clone();
        let screen_state = self.screen_state.clone();
        let action_handler = self.action_handler.clone();
        self.effects_panel.update(cx, move |panel, _| {
            panel.set_context_action_handler(move |action, panel, cx| match action {
                MeetingEffectsAction::SelectBackground(selected_background) => {
                    *shared_background.borrow_mut() = selected_background.clone();
                    let prejoin_background = selected_background.clone();
                    let _ = prejoin.update(cx, move |view, cx| {
                        view.background_choice = prejoin_background;
                        cx.notify();
                    });
                    let live_background = selected_background.clone();
                    let _ = live.update(cx, move |view, cx| {
                        view.background_choice = live_background;
                        cx.notify();
                    });
                    if let Some(handler) = &action_handler {
                        let action = match screen_state.get() {
                            MeetingScreen::Prejoin => MeetingViewAction::Prejoin(
                                MeetingPrejoinAction::SelectBackground(selected_background),
                            ),
                            MeetingScreen::Live => MeetingViewAction::Live(
                                MeetingLiveAction::SetBackground(selected_background),
                            ),
                            MeetingScreen::CompanionSelection => return,
                        };
                        handler(action);
                    }
                }
                MeetingEffectsAction::LoadCustomBackground => {
                    *shared_background.borrow_mut() = "custom".to_owned();
                    let _ = prejoin.update(cx, |view, cx| {
                        view.background_choice = "custom".to_owned();
                        cx.notify();
                    });
                    let _ = live.update(cx, |view, cx| {
                        view.background_choice = "custom".to_owned();
                        cx.notify();
                    });
                    if let Some(handler) = &action_handler {
                        let action = match screen_state.get() {
                            MeetingScreen::Prejoin => MeetingViewAction::Prejoin(
                                MeetingPrejoinAction::LoadCustomBackground,
                            ),
                            MeetingScreen::Live => {
                                MeetingViewAction::Live(MeetingLiveAction::LoadCustomBackground)
                            }
                            MeetingScreen::CompanionSelection => return,
                        };
                        handler(action);
                    }
                }
                MeetingEffectsAction::ToggleAdjustment(adjustment) => {
                    let (name, enabled) = match adjustment {
                        super::CameraAdjustment::AutoFraming => {
                            ("auto_framing".to_owned(), panel.auto_framing)
                        }
                        super::CameraAdjustment::AdjustBrightness => {
                            ("brightness".to_owned(), panel.adjust_brightness)
                        }
                        super::CameraAdjustment::SoftFocus => {
                            ("soft_focus".to_owned(), panel.soft_focus)
                        }
                    };
                    if let Some(handler) = &action_handler {
                        let action =
                            match screen_state.get() {
                                MeetingScreen::Prejoin => MeetingViewAction::Prejoin(
                                    MeetingPrejoinAction::SetCameraAdjustment { name, enabled },
                                ),
                                MeetingScreen::Live => MeetingViewAction::Live(
                                    MeetingLiveAction::SetCameraAdjustment { name, enabled },
                                ),
                                MeetingScreen::CompanionSelection => return,
                            };
                        handler(action);
                        if adjustment == super::CameraAdjustment::SoftFocus && enabled {
                            let strength_action = match screen_state.get() {
                                MeetingScreen::Prejoin => MeetingViewAction::Prejoin(
                                    MeetingPrejoinAction::SetSoftFocusStrength(
                                        panel.soft_focus_strength,
                                    ),
                                ),
                                MeetingScreen::Live => MeetingViewAction::Live(
                                    MeetingLiveAction::SetSoftFocusStrength(
                                        panel.soft_focus_strength,
                                    ),
                                ),
                                MeetingScreen::CompanionSelection => return,
                            };
                            handler(strength_action);
                        }
                    }
                }
                MeetingEffectsAction::SetSoftFocusStrength(strength) => {
                    if let Some(handler) = &action_handler {
                        let action = match screen_state.get() {
                            MeetingScreen::Prejoin => MeetingViewAction::Prejoin(
                                MeetingPrejoinAction::SetSoftFocusStrength(strength),
                            ),
                            MeetingScreen::Live => MeetingViewAction::Live(
                                MeetingLiveAction::SetSoftFocusStrength(strength),
                            ),
                            MeetingScreen::CompanionSelection => return,
                        };
                        handler(action);
                    }
                }
                MeetingEffectsAction::ToggleExpanded | MeetingEffectsAction::Close => {}
            });
        });
    }

    pub fn set_action_handler(
        &mut self,
        cx: &mut Context<Self>,
        handler: impl Fn(MeetingViewAction) + 'static,
    ) {
        let handler = Rc::new(handler);
        let prejoin_handler = handler.clone();
        self.prejoin.update(cx, move |view, _| {
            view.set_action_handler(move |action| {
                prejoin_handler(MeetingViewAction::Prejoin(action))
            })
        });
        let live_handler = handler.clone();
        self.live.update(cx, move |view, _| {
            view.set_action_handler(move |action| live_handler(MeetingViewAction::Live(action)))
        });
        let companion_handler = handler.clone();
        self.companion.update(cx, move |view, _| {
            view.set_action_handler(move |action| {
                companion_handler(MeetingViewAction::Companion(action))
            })
        });
        self.action_handler = Some(handler);
        self.wire_effects_panel_handler(cx);
        cx.notify();
    }

    pub fn set_prejoin_data(
        &self,
        cx: &mut Context<Self>,
        title: impl Into<String>,
        join_url: impl Into<String>,
    ) {
        let title = title.into();
        let join_url = join_url.into();
        let live_title = title.clone();
        let live_join_url = join_url.clone();
        self.prejoin.update(cx, move |view, cx| {
            view.meeting_title = title;
            view.join_url = join_url;
            cx.notify();
        });
        self.live.update(cx, move |view, cx| {
            view.meeting_title = live_title;
            view.set_meeting_join_url(live_join_url);
            cx.notify();
        });
    }

    pub fn set_invite_on_join(&mut self, invite_on_join: bool) {
        self.invite_on_join = invite_on_join;
    }

    pub fn set_prejoin_create_on_join(&self, cx: &mut Context<Self>, enabled: bool) {
        self.prejoin.update(cx, move |view, cx| {
            view.create_on_join = enabled;
            cx.notify();
        });
    }

    pub fn set_prejoin_devices(
        &self,
        cx: &mut Context<Self>,
        cameras: Vec<MediaDevice>,
        microphones: Vec<MediaDevice>,
        speakers: Vec<MediaDevice>,
    ) {
        self.prejoin.update(cx, move |view, cx| {
            view.sync_devices(cameras, microphones, speakers, cx);
        });
    }

    pub fn set_prejoin_preferences(
        &self,
        cx: &mut Context<Self>,
        camera_on: bool,
        microphone_on: bool,
        audio_mode: AudioMode,
        background: impl Into<String>,
    ) {
        let background = background.into();
        self.set_background_choice(cx, background.clone());
        self.prejoin.update(cx, move |view, cx| {
            view.set_preferences(camera_on, microphone_on, audio_mode, background);
            cx.notify();
        });
    }

    pub fn set_background_choice(&self, cx: &mut Context<Self>, background: impl Into<String>) {
        let background = background.into();
        *self.shared_background.borrow_mut() = background.clone();
        let prejoin_background = background.clone();
        self.prejoin.update(cx, move |view, cx| {
            view.background_choice = prejoin_background;
            cx.notify();
        });
        let live_background = background.clone();
        self.live.update(cx, move |view, cx| {
            view.background_choice = live_background;
            cx.notify();
        });
        self.effects_panel.update(cx, move |panel, cx| {
            panel.selected_background = background;
            cx.notify();
        });
    }

    pub fn set_prejoin_camera_status(
        &self,
        cx: &mut Context<Self>,
        state: CameraPreviewState,
        issue: impl Into<String>,
    ) {
        let issue = issue.into();
        self.prejoin.update(cx, move |view, cx| {
            view.set_camera_status(state, issue);
            cx.notify();
        });
    }

    pub fn set_companion_data(&self, cx: &mut Context<Self>, title: String, is_meeting: bool) {
        self.companion.update(cx, move |view, cx| {
            view.set_call_data(title, is_meeting);
            cx.notify();
        });
    }

    pub fn set_companion_join_status(
        &self,
        cx: &mut Context<Self>,
        joining: bool,
        issue: impl Into<String>,
    ) {
        let issue = issue.into();
        self.companion.update(cx, move |view, cx| {
            view.set_join_status(joining, issue);
            cx.notify();
        });
    }

    pub fn set_prejoin_join_status(
        &self,
        cx: &mut Context<Self>,
        preparing: bool,
        issue: impl Into<String>,
    ) {
        let issue = issue.into();
        let companion_issue = issue.clone();
        self.prejoin.update(cx, move |view, cx| {
            view.set_join_status(preparing, issue);
            cx.notify();
        });
        self.companion.update(cx, move |view, cx| {
            view.set_join_status(preparing, companion_issue);
            cx.notify();
        });
    }

    pub fn set_live_state(
        &self,
        cx: &mut Context<Self>,
        call_state: impl Into<String>,
        issue: impl Into<String>,
        participants: Vec<MeetingParticipant>,
        microphone_on: bool,
        camera_on: bool,
        screen_share_active: bool,
    ) {
        let call_state = call_state.into();
        let issue = issue.into();
        self.live.update(cx, move |view, cx| {
            view.set_call_state(call_state, issue, cx);
            view.set_participants(participants);
            view.set_media_state(microphone_on, camera_on, screen_share_active);
            view.sync_waiting_prompt(cx);
            cx.notify();
        });
    }

    pub fn set_live_participants(
        &self,
        cx: &mut Context<Self>,
        participants: Vec<MeetingParticipant>,
    ) {
        self.live.update(cx, move |view, cx| {
            view.set_participants(participants);
            cx.notify();
        });
    }

    pub fn set_live_network_stats(
        &self,
        cx: &mut Context<Self>,
        stats: Option<MeetingNetworkStats>,
    ) {
        self.live.update(cx, move |view, cx| {
            view.set_network_stats(stats);
            cx.notify();
        });
    }

    pub fn set_live_participant_video_frames(
        &self,
        cx: &mut Context<Self>,
        frames: HashMap<String, Arc<RenderImage>>,
    ) {
        self.live.update(cx, move |view, cx| {
            view.set_participant_video_frames(frames);
            cx.notify();
        });
    }

    pub fn set_live_elapsed_seconds(&self, cx: &mut Context<Self>, seconds: u64) {
        self.live.update(cx, move |view, cx| {
            view.set_elapsed_seconds(seconds, cx);
            cx.notify();
        });
    }
}

impl Render for MeetingView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let screen = match self.screen {
            MeetingScreen::Prejoin => self.prejoin.clone().into_any_element(),
            MeetingScreen::CompanionSelection => self.companion.clone().into_any_element(),
            MeetingScreen::Live => div()
                .size_full()
                .child(self.live.clone())
                .with_animation(
                    ("meeting-live-enter", self.live_entry_generation),
                    Animation::new(Duration::from_millis(180))
                        .with_easing(|delta| 1.0 - (1.0 - delta).powi(3)),
                    |element, delta| element.opacity(delta),
                )
                .into_any_element(),
        };
        div()
            .relative()
            .w_full()
            .h_full()
            .child(screen)
            .child(self.effects_panel.clone().into_any_element())
            .child(self.resize_handles.clone())
            .into_any_element()
    }
}
