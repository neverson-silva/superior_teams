use super::*;
use fluent_ui::{
    ThemeId, ThemeResolver,
    components::{Button, ButtonAppearance, ButtonSize, TabItem, TabList, TabListAppearance},
};
use gpui::{FocusHandle, Pixels, Size};
use std::collections::HashSet;

const FEEDBACK_WINDOW_MAX_WIDTH: f32 = 800.;
const FEEDBACK_WINDOW_COMPACT_HEIGHT: f32 = 260.;
const FEEDBACK_WINDOW_PROBLEM_HEIGHT: f32 = 500.;
const FEEDBACK_WINDOW_MIN_WIDTH: f32 = 560.;
const FEEDBACK_WINDOW_MIN_HEIGHT: f32 = 240.;
const FEEDBACK_TWO_COLUMN_BREAKPOINT: f32 = 680.;

pub(super) fn feedback_window_dimensions(available: Size<Pixels>) -> Size<Pixels> {
    size(
        available.width.min(px(FEEDBACK_WINDOW_MAX_WIDTH)),
        available.height.min(px(FEEDBACK_WINDOW_COMPACT_HEIGHT)),
    )
}

pub(super) fn feedback_problem_window_dimensions(available: Size<Pixels>) -> Size<Pixels> {
    size(
        available.width.min(px(FEEDBACK_WINDOW_MAX_WIDTH)),
        available.height.min(px(FEEDBACK_WINDOW_PROBLEM_HEIGHT)),
    )
}

pub(super) fn feedback_window_min_dimensions(available: Size<Pixels>) -> Size<Pixels> {
    size(
        available.width.min(px(FEEDBACK_WINDOW_MIN_WIDTH)),
        available.height.min(px(FEEDBACK_WINDOW_MIN_HEIGHT)),
    )
}

fn feedback_uses_two_columns(window_width: Pixels) -> bool {
    window_width >= px(FEEDBACK_TWO_COLUMN_BREAKPOINT)
}

fn feedback_shows_issue_details(rating: Option<FeedbackRating>) -> bool {
    rating != Some(FeedbackRating::Good)
}

/// Opens the real feedback view without starting the application backend.
/// This mirrors the incoming-call preview entry point for visual validation.
#[cfg(debug_assertions)]
pub(crate) fn run_preview() {
    gpui_platform::application().run(|cx| {
        #[cfg(target_os = "macos")]
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(mtm)
                .setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Regular);
        }

        let visible = cx.primary_display().map(|display| display.visible_bounds());
        let available = visible
            .as_ref()
            .map(|bounds| bounds.size)
            .unwrap_or_else(|| size(px(1120.), px(700.)));
        let dimensions = feedback_problem_window_dimensions(available);
        let compact_dimensions = feedback_window_dimensions(available);
        let minimum_dimensions = feedback_window_min_dimensions(available);
        let bounds = visible
            .map(|visible| {
                Bounds::new(
                    point(
                        visible.origin.x + (visible.size.width - dimensions.width) / 2.,
                        visible.origin.y + (visible.size.height - dimensions.height) / 2.,
                    ),
                    dimensions,
                )
            })
            .unwrap_or_else(|| Bounds::centered(None, dimensions, cx));
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(minimum_dimensions),
            focus: true,
            show: true,
            is_movable: true,
            is_resizable: false,
            is_minimizable: true,
            window_background: gpui::WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        let role = WindowRole::MeetingFeedback;
        role.configure_options(&mut options);
        let mut chrome = WindowChromePolicy::current();
        chrome.window_title = "Superior Teams";
        chrome.configure_window_options(&mut options);
        options.is_resizable = false;
        options.is_movable = true;
        options.is_minimizable = true;
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(gpui::WindowDecorations::Server);
        }

        let (intents, mut actions) = mpsc::unbounded_channel();
        cx.activate(true);
        cx.spawn(async move |cx| {
            let window = match cx
                .open_window(options, move |window, cx| {
                    window.set_window_title("Superior Teams");
                    let close_sender = intents.clone();
                    window.on_window_should_close(cx, move |_, _| {
                        let _ = close_sender
                            .send(AppIntent::MeetingFeedback(MeetingFeedbackAction::Dismiss));
                        false
                    });
                    let theme = Theme::from_variant_for_appearance(
                        ThemeVariant::Dark,
                        gpui::WindowAppearance::Dark,
                    );
                    cx.new(|view_cx| {
                        MeetingFeedbackView::new(
                            theme,
                            Locale::PtBr,
                            intents,
                            compact_dimensions,
                            dimensions,
                            view_cx,
                        )
                    })
                })
                .await
            {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("Could not open feedback preview window: {error}");
                    let _ = cx.update(|cx| cx.quit());
                    return;
                }
            };

            let _ = window.update(cx, |_, window, _| window.activate_window());

            if actions.recv().await.is_some() {
                let _ = window.update(cx, |_, window, _| {
                    WindowRole::release_native_window(window);
                    window.remove_window();
                });
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeedbackTab {
    Video,
    ScreenSharing,
    Audio,
}

impl FeedbackTab {
    fn from_value(value: &str) -> Self {
        match value {
            "sharing" => Self::ScreenSharing,
            "audio" => Self::Audio,
            _ => Self::Video,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeedbackRating {
    Poor,
    Good,
}

#[derive(Clone, Copy)]
struct FeedbackIssue {
    id: FeedbackIssueId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FeedbackIssueId {
    VideoSync,
    VideoQuality,
    OtherTooDark,
    VideoFroze,
    NoVideoReceived,
    VideoStopped,
    OtherCouldntSeeVideo,
    VideoBlur,
    ShareCouldntSee,
    ShareBlurry,
    ShareFroze,
    ShareStopped,
    ShareCouldntStart,
    ShareOtherCouldntSee,
    ShareLagged,
    ShareOther,
    AudioCouldntHear,
    AudioOtherCouldntHear,
    AudioQuality,
    AudioCutOut,
    AudioEcho,
    AudioDelay,
    AudioVolume,
    AudioOther,
}

impl FeedbackIssueId {
    const fn as_str(self) -> &'static str {
        match self {
            Self::VideoSync => "video-sync",
            Self::VideoQuality => "video-quality",
            Self::OtherTooDark => "other-too-dark",
            Self::VideoFroze => "video-froze",
            Self::NoVideoReceived => "no-video-received",
            Self::VideoStopped => "video-stopped",
            Self::OtherCouldntSeeVideo => "other-couldnt-see-video",
            Self::VideoBlur => "video-blur",
            Self::ShareCouldntSee => "share-couldnt-see",
            Self::ShareBlurry => "share-blurry",
            Self::ShareFroze => "share-froze",
            Self::ShareStopped => "share-stopped",
            Self::ShareCouldntStart => "share-couldnt-start",
            Self::ShareOtherCouldntSee => "share-other-couldnt-see",
            Self::ShareLagged => "share-lagged",
            Self::ShareOther => "share-other",
            Self::AudioCouldntHear => "audio-couldnt-hear",
            Self::AudioOtherCouldntHear => "audio-other-couldnt-hear",
            Self::AudioQuality => "audio-quality",
            Self::AudioCutOut => "audio-cut-out",
            Self::AudioEcho => "audio-echo",
            Self::AudioDelay => "audio-delay",
            Self::AudioVolume => "audio-volume",
            Self::AudioOther => "audio-other",
        }
    }
}

const VIDEO_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue {
        id: FeedbackIssueId::VideoSync,
    },
    FeedbackIssue {
        id: FeedbackIssueId::VideoQuality,
    },
    FeedbackIssue {
        id: FeedbackIssueId::OtherTooDark,
    },
    FeedbackIssue {
        id: FeedbackIssueId::VideoFroze,
    },
    FeedbackIssue {
        id: FeedbackIssueId::NoVideoReceived,
    },
    FeedbackIssue {
        id: FeedbackIssueId::VideoStopped,
    },
    FeedbackIssue {
        id: FeedbackIssueId::OtherCouldntSeeVideo,
    },
    FeedbackIssue {
        id: FeedbackIssueId::VideoBlur,
    },
];

const SCREEN_SHARING_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue {
        id: FeedbackIssueId::ShareCouldntSee,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareBlurry,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareFroze,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareStopped,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareCouldntStart,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareOtherCouldntSee,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareLagged,
    },
    FeedbackIssue {
        id: FeedbackIssueId::ShareOther,
    },
];

const AUDIO_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue {
        id: FeedbackIssueId::AudioCouldntHear,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioOtherCouldntHear,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioQuality,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioCutOut,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioEcho,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioDelay,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioVolume,
    },
    FeedbackIssue {
        id: FeedbackIssueId::AudioOther,
    },
];

pub(super) struct MeetingFeedbackView {
    theme: Theme,
    locale: Locale,
    tab: FeedbackTab,
    rating: Option<FeedbackRating>,
    selected_issues: HashSet<FeedbackIssueId>,
    tab_list: Entity<TabList>,
    poor_rating_focus: Option<FocusHandle>,
    good_rating_focus: Option<FocusHandle>,
    compact_window_dimensions: Size<Pixels>,
    problem_window_dimensions: Size<Pixels>,
    intents: mpsc::UnboundedSender<AppIntent>,
}

impl MeetingFeedbackView {
    pub fn new(
        theme: Theme,
        locale: Locale,
        intents: mpsc::UnboundedSender<AppIntent>,
        compact_window_dimensions: Size<Pixels>,
        problem_window_dimensions: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Self {
        let video = tr(locale, "meeting-feedback.tab.video", "Video");
        let sharing = tr(locale, "meeting-feedback.tab.sharing", "Screen sharing");
        let audio = tr(locale, "meeting-feedback.tab.audio", "Audio");
        let tabs = vec![
            TabItem::new("video", video),
            TabItem::new("sharing", sharing),
            TabItem::new("audio", audio),
        ];
        let resolved_theme = resolved_fluent_theme(theme);
        let select_tab = cx.listener(|this, value, _, cx| {
            this.tab = FeedbackTab::from_value(value);
            cx.notify();
        });
        let tab_list = cx.new(|_| {
            TabList::new("meeting-feedback-category-tabs", tabs, resolved_theme)
                .default_selected_value("video")
                .appearance(TabListAppearance::Subtle)
                .size(ButtonSize::Medium)
                .on_select(select_tab)
        });

        Self {
            theme,
            locale,
            tab: FeedbackTab::Video,
            rating: None,
            selected_issues: HashSet::new(),
            tab_list,
            poor_rating_focus: None,
            good_rating_focus: None,
            compact_window_dimensions,
            problem_window_dimensions,
            intents,
        }
    }

    fn issues(&self) -> &'static [FeedbackIssue; 8] {
        match self.tab {
            FeedbackTab::Video => &VIDEO_ISSUES,
            FeedbackTab::ScreenSharing => &SCREEN_SHARING_ISSUES,
            FeedbackTab::Audio => &AUDIO_ISSUES,
        }
    }

    fn rating_button(
        &self,
        rating: FeedbackRating,
        emoji: &'static str,
        label: SharedString,
        tab_stop: bool,
        focus: FocusHandle,
        other_focus: FocusHandle,
        other_rating: FeedbackRating,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let selected = self.rating == Some(rating);
        let label_for_accessibility = label.clone();
        let option_id = match rating {
            FeedbackRating::Poor => "meeting-feedback-rating-poor",
            FeedbackRating::Good => "meeting-feedback-rating-good",
        };

        div()
            .id(option_id)
            .w(px(148.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(5.))
            .role(gpui::Role::RadioButton)
            .aria_label(label_for_accessibility)
            .aria_selected(selected)
            .focusable()
            .tab_stop(tab_stop)
            .track_focus(&focus)
            .focus_visible(|style| {
                style
                    .border_1()
                    .border_color(rgb(theme.color_rgb("feedbackFocus")))
            })
            .hover(|style| style.bg(rgb(theme.color_rgb("feedbackSurfaceSelected"))))
            .cursor_pointer()
            .child(
                div()
                    .size(px(60.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if selected {
                        theme.color_rgb("feedbackFocus")
                    } else {
                        theme.color_rgb("feedbackBorder")
                    }))
                    .bg(rgb(if selected {
                        theme.color_rgb("feedbackSurfaceSelected")
                    } else {
                        theme.color_rgb("feedbackSurface")
                    }))
                    .text_size(px(36.))
                    .child(emoji),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .whitespace_nowrap()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .text_color(rgb(theme.color_rgb("feedbackText")))
                    .child(label),
            )
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    if matches!(key.as_str(), "enter" | "return" | "space" | " ") {
                        this.select_rating(rating, window, cx);
                        cx.stop_propagation();
                    } else if matches!(key.as_str(), "arrowleft" | "left" | "arrowup" | "up") {
                        this.select_rating(other_rating, window, cx);
                        window.focus(&other_focus, cx);
                        cx.stop_propagation();
                    } else if matches!(key.as_str(), "arrowright" | "right" | "arrowdown" | "down")
                    {
                        this.select_rating(other_rating, window, cx);
                        window.focus(&other_focus, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_rating(rating, window, cx);
            }))
    }

    fn issue_row(&self, issue: FeedbackIssue, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let checked = self.selected_issues.contains(&issue.id);
        let label = tr(
            self.locale,
            &format!("meeting-feedback.issue.{}", issue.id.as_str()),
            "Feedback issue",
        );
        let id = issue.id;
        div()
            .id(format!("meeting-feedback-issue-{}", id.as_str()))
            .w_full()
            .min_h(px(30.))
            .py(px(4.))
            .flex()
            .items_start()
            .gap(px(10.))
            .role(gpui::Role::CheckBox)
            .aria_label(label.clone())
            .aria_toggled(if checked {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_index(0)
            .focus_visible(|style| style.bg(rgb(theme.color_rgb("feedbackSurfaceSelected"))))
            .hover(|style| style.bg(rgb(theme.color_rgb("feedbackSurfaceSelected"))))
            .text_size(px(13.5))
            .line_height(px(19.))
            .text_color(rgb(theme.color_rgb("feedbackSecondaryText")))
            .cursor_pointer()
            .child(
                div()
                    .mt(px(1.))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(if checked {
                        theme.color_rgb("feedbackFocus")
                    } else {
                        theme.color_rgb("feedbackSecondaryText")
                    }))
                    .when(checked, |checkbox| {
                        checkbox.bg(rgb(theme.color_rgb("feedbackAccent"))).child(
                            crate::ui::assets::fluent_icon("CheckmarkRegular", "light", 11.),
                        )
                    }),
            )
            .child(div().flex_1().min_w(px(0.)).child(label))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(
                    event.keystroke.key.to_ascii_lowercase().as_str(),
                    "enter" | "space" | " "
                ) {
                    toggle_issue(this, id);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle_issue(this, id);
                cx.notify();
            }))
    }

    fn close_action(&self) {
        let _ = self
            .intents
            .send(AppIntent::MeetingFeedback(MeetingFeedbackAction::Dismiss));
    }

    fn select_rating(
        &mut self,
        rating: FeedbackRating,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rating = Some(rating);
        window.resize(if rating == FeedbackRating::Poor {
            self.problem_window_dimensions
        } else {
            self.compact_window_dimensions
        });
        cx.notify();
    }
}

fn toggle_issue(view: &mut MeetingFeedbackView, id: FeedbackIssueId) {
    if !view.selected_issues.insert(id) {
        view.selected_issues.remove(&id);
    }
}

fn resolved_fluent_theme(theme: Theme) -> fluent_ui::ResolvedTheme {
    let id = match theme.variant {
        ThemeVariant::Dark => ThemeId::Dark,
        ThemeVariant::Light => ThemeId::Light,
        ThemeVariant::Classic => ThemeId::Classic,
        ThemeVariant::HighContrast => ThemeId::HighContrast,
        ThemeVariant::System if theme.is_dark => ThemeId::Dark,
        ThemeVariant::System => ThemeId::Light,
    };
    ThemeResolver.resolve(id)
}

impl Render for MeetingFeedbackView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = tr(
            self.locale,
            "meeting-feedback.title",
            "How was the call quality?",
        );
        let improve = tr(
            self.locale,
            "meeting-feedback.improve",
            "What should we improve?",
        );
        let poor = tr(self.locale, "meeting-feedback.rating.poor", "Poor");
        let good = tr(self.locale, "meeting-feedback.rating.good", "Good");
        let unavailable = tr(
            self.locale,
            "meeting-feedback.disclaimer",
            "Feedback cannot be sent in this version. Your selections will be discarded when you close this window.",
        );
        let send_unavailable = tr(self.locale, "meeting-feedback.submit", "Unavailable");
        let ignore = tr(self.locale, "meeting-feedback.ignore", "Skip");
        let issues = *self.issues();
        let (left_issues, right_issues) = issues.split_at(4);
        let use_two_columns = feedback_uses_two_columns(window.bounds().size.width);
        let poor_focus = self
            .poor_rating_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let good_focus = self
            .good_rating_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let poor_is_tab_stop = self.rating == Some(FeedbackRating::Poor) || self.rating.is_none();
        let good_is_tab_stop = self.rating == Some(FeedbackRating::Good);
        let resolved_theme = resolved_fluent_theme(self.theme);

        let mut body = div()
            .id("meeting-feedback-content")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(px(12.))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(23.))
                    .line_height(px(30.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(self.theme.color_rgb("feedbackText")))
                    .child(title.clone()),
            )
            .child(
                div()
                    .id("meeting-feedback-rating-group")
                    .mt(px(16.))
                    .w_full()
                    .flex()
                    .items_start()
                    .justify_center()
                    .gap(px(24.))
                    .role(gpui::Role::RadioGroup)
                    .aria_label(title)
                    .child(self.rating_button(
                        FeedbackRating::Poor,
                        "👎",
                        poor,
                        poor_is_tab_stop,
                        poor_focus.clone(),
                        good_focus.clone(),
                        FeedbackRating::Good,
                        cx,
                    ))
                    .child(self.rating_button(
                        FeedbackRating::Good,
                        "👍",
                        good,
                        good_is_tab_stop,
                        good_focus.clone(),
                        poor_focus,
                        FeedbackRating::Poor,
                        cx,
                    )),
            );

        if feedback_shows_issue_details(self.rating) {
            let mut issue_grid = div()
                .id("meeting-feedback-issue-grid")
                .mt(px(10.))
                .w_full()
                .flex()
                .gap(px(18.));
            if use_two_columns {
                issue_grid = issue_grid
                    .flex_row()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .children(left_issues.iter().map(|issue| self.issue_row(*issue, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .children(right_issues.iter().map(|issue| self.issue_row(*issue, cx))),
                    );
            } else {
                issue_grid = issue_grid
                    .flex_col()
                    .gap(px(2.))
                    .children(issues.iter().map(|issue| self.issue_row(*issue, cx)));
            }

            let feedback_tabs = self.tab_list.clone();
            body = body.child(
                div()
                    .id("meeting-feedback-problem-details")
                    .mt(px(22.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(23.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(self.theme.color_rgb("feedbackText")))
                            .child(improve),
                    )
                    .child(
                        div()
                            .id("meeting-feedback-category-tab-list")
                            .mt(px(8.))
                            .w_full()
                            .flex()
                            .children([feedback_tabs]),
                    )
                    .child(issue_grid),
            );
        }

        let design_theme = resolved_theme;
        let ignore_button = Button::new("meeting-feedback-ignore", ignore, design_theme)
            .appearance(ButtonAppearance::Secondary)
            .size(ButtonSize::Medium)
            .on_click(cx.listener(|this, _, _, _| this.close_action()))
            .render();
        let disabled_send_button =
            Button::new("meeting-feedback-submit", send_unavailable, design_theme)
                .appearance(ButtonAppearance::Primary)
                .size(ButtonSize::Medium)
                .disabled(true)
                .render();

        div()
            .id("meeting-call-feedback-screen")
            .size_full()
            .flex()
            .justify_center()
            .bg(rgb(self.theme.color_rgb("feedbackSurface")))
            .font(crate::ui::theme::application_ui_font())
            .text_color(rgb(self.theme.color_rgb("feedbackText")))
            .child(
                div()
                    .w_full()
                    .max_w(px(FEEDBACK_WINDOW_MAX_WIDTH))
                    .h_full()
                    .flex()
                    .flex_col()
                    .px(px(28.))
                    .py(px(20.))
                    .child(body)
                    .child(
                        div()
                            .id("meeting-feedback-footer")
                            .flex_none()
                            .mt(px(6.))
                            .pt(px(12.))
                            .border_t_1()
                            .border_color(rgb(self.theme.color_rgb("feedbackBorder")))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(rgb(self.theme.color_rgb("feedbackSecondaryText")))
                                    .child(unavailable),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(10.))
                                    .child(ignore_button)
                                    .child(disabled_send_button),
                            ),
                    ),
            )
            .on_action(cx.listener(|this, _: &CloseMeetingFeedbackWindow, _, _| {
                this.close_action();
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("escape") {
                    this.close_action();
                    cx.stop_propagation();
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FEEDBACK_TWO_COLUMN_BREAKPOINT, FeedbackRating, feedback_problem_window_dimensions,
        feedback_shows_issue_details, feedback_uses_two_columns, feedback_window_dimensions,
        feedback_window_min_dimensions,
    };
    use gpui::{px, size};

    #[test]
    fn feedback_window_uses_compact_and_problem_sized_dimensions() {
        assert_eq!(
            feedback_window_dimensions(size(px(1440.), px(900.))),
            size(px(800.), px(260.))
        );
        assert_eq!(
            feedback_problem_window_dimensions(size(px(1440.), px(900.))),
            size(px(800.), px(500.))
        );
    }

    #[test]
    fn feedback_window_fits_smaller_visible_areas() {
        assert_eq!(
            feedback_window_dimensions(size(px(520.), px(440.))),
            size(px(520.), px(260.))
        );
        assert_eq!(
            feedback_window_min_dimensions(size(px(520.), px(440.))),
            size(px(520.), px(240.))
        );
        assert_eq!(
            feedback_problem_window_dimensions(size(px(500.), px(320.))),
            size(px(500.), px(320.))
        );
        assert_eq!(
            feedback_window_min_dimensions(size(px(500.), px(320.))),
            size(px(500.), px(240.))
        );
    }

    #[test]
    fn feedback_problem_details_are_visible_before_a_rating_is_selected() {
        assert!(feedback_shows_issue_details(None));
        assert!(feedback_shows_issue_details(Some(FeedbackRating::Poor)));
        assert!(!feedback_shows_issue_details(Some(FeedbackRating::Good)));
    }

    #[test]
    fn feedback_checklist_switches_columns_at_the_responsive_breakpoint() {
        assert!(!feedback_uses_two_columns(px(
            FEEDBACK_TWO_COLUMN_BREAKPOINT - 1.
        )));
        assert!(feedback_uses_two_columns(px(
            FEEDBACK_TWO_COLUMN_BREAKPOINT
        )));
    }
}
