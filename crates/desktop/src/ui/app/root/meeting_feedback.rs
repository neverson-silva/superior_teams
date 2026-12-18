use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeedbackTab {
    Video,
    ScreenSharing,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeedbackRating {
    Poor,
    Good,
}

#[derive(Clone, Copy)]
struct FeedbackIssue {
    id: &'static str,
}

const VIDEO_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue { id: "video-sync" },
    FeedbackIssue {
        id: "video-quality",
    },
    FeedbackIssue {
        id: "other-too-dark",
    },
    FeedbackIssue { id: "video-froze" },
    FeedbackIssue {
        id: "no-video-received",
    },
    FeedbackIssue {
        id: "video-stopped",
    },
    FeedbackIssue {
        id: "other-couldnt-see-video",
    },
    FeedbackIssue { id: "video-blur" },
];

const SCREEN_SHARING_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue {
        id: "share-couldnt-see",
    },
    FeedbackIssue { id: "share-blurry" },
    FeedbackIssue { id: "share-froze" },
    FeedbackIssue {
        id: "share-stopped",
    },
    FeedbackIssue {
        id: "share-couldnt-start",
    },
    FeedbackIssue {
        id: "share-other-couldnt-see",
    },
    FeedbackIssue { id: "share-lagged" },
    FeedbackIssue { id: "share-other" },
];

const AUDIO_ISSUES: [FeedbackIssue; 8] = [
    FeedbackIssue {
        id: "audio-couldnt-hear",
    },
    FeedbackIssue {
        id: "audio-other-couldnt-hear",
    },
    FeedbackIssue {
        id: "audio-quality",
    },
    FeedbackIssue {
        id: "audio-cut-out",
    },
    FeedbackIssue { id: "audio-echo" },
    FeedbackIssue { id: "audio-delay" },
    FeedbackIssue { id: "audio-volume" },
    FeedbackIssue { id: "audio-other" },
];

pub(super) struct MeetingFeedbackView {
    theme: Theme,
    locale: Locale,
    tab: FeedbackTab,
    rating: Option<FeedbackRating>,
    selected_issues: HashSet<&'static str>,
    intents: mpsc::UnboundedSender<AppIntent>,
}

impl MeetingFeedbackView {
    pub fn new(theme: Theme, locale: Locale, intents: mpsc::UnboundedSender<AppIntent>) -> Self {
        Self {
            theme,
            locale,
            tab: FeedbackTab::Video,
            rating: None,
            selected_issues: HashSet::new(),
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

    fn category_button(
        &self,
        tab: FeedbackTab,
        icon: &'static str,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let selected = self.tab == tab;
        div()
            .id(match tab {
                FeedbackTab::Video => "meeting-feedback-tab-video",
                FeedbackTab::ScreenSharing => "meeting-feedback-tab-sharing",
                FeedbackTab::Audio => "meeting-feedback-tab-audio",
            })
            .w(px(match tab {
                FeedbackTab::Video => 80.,
                FeedbackTab::ScreenSharing => 198.,
                FeedbackTab::Audio => 66.,
            }))
            .h(px(24.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .border_b_2()
            .border_color(rgb(if selected {
                theme.color_rgb("feedbackFocus")
            } else {
                theme.color_rgb("feedbackSurface")
            }))
            .text_size(px(12.5))
            .text_color(rgb(if selected {
                theme.color_rgb("feedbackText")
            } else {
                theme.color_rgb("feedbackSecondaryText")
            }))
            .cursor_pointer()
            .child(crate::ui::assets::fluent_icon(icon, "light", 13.))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
    }

    fn issue_row(&self, issue: FeedbackIssue, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let checked = self.selected_issues.contains(issue.id);
        let label = tr(
            self.locale,
            &format!("meeting-feedback.issue.{}", issue.id),
            "Feedback issue",
        );
        let id = issue.id;
        div()
            .id(format!("meeting-feedback-issue-{id}"))
            .min_h(px(24.))
            .flex()
            .items_start()
            .gap(px(12.))
            .text_size(px(13.))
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
                    .rounded(px(2.))
                    .border_1()
                    .border_color(rgb(if checked {
                        theme.color_rgb("feedbackFocus")
                    } else {
                        theme.color_rgb("feedbackSecondaryText")
                    }))
                    .when(checked, |checkbox| {
                        checkbox.bg(rgb(theme.color_rgb("feedbackAccent"))).child(
                            crate::ui::assets::fluent_icon("CheckmarkRegular", "light", 12.),
                        )
                    }),
            )
            .child(div().flex_1().min_w(px(0.)).child(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.selected_issues.insert(id) {
                    this.selected_issues.remove(id);
                }
                cx.notify();
            }))
    }

    fn rating_button(
        &self,
        rating: FeedbackRating,
        emoji: &'static str,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = self.theme;
        let selected = self.rating == Some(rating);
        div()
            .w(px(62.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3.))
            .child(
                div()
                    .id(match rating {
                        FeedbackRating::Poor => "meeting-feedback-rating-poor",
                        FeedbackRating::Good => "meeting-feedback-rating-good",
                    })
                    .size(px(63.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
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
                    .text_size(px(39.))
                    .cursor_pointer()
                    .child(emoji)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rating = Some(rating);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_size(px(13.5))
                    .text_color(rgb(theme.color_rgb("feedbackText")))
                    .child(label),
            )
    }

    fn close_action(&self, action: MeetingFeedbackAction) {
        let _ = self.intents.send(AppIntent::MeetingFeedback(action));
    }
}

impl Render for MeetingFeedbackView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let video = tr(self.locale, "meeting-feedback.tab.video", "Video");
        let sharing = tr(
            self.locale,
            "meeting-feedback.tab.sharing",
            "Screen sharing",
        );
        let audio = tr(self.locale, "meeting-feedback.tab.audio", "Audio");
        let poor = tr(self.locale, "meeting-feedback.rating.poor", "Poor");
        let good = tr(self.locale, "meeting-feedback.rating.good", "Good");
        let disclaimer = tr(
            self.locale,
            "meeting-feedback.disclaimer",
            "When you send feedback to Microsoft, it will be used to improve Microsoft products and services.",
        );
        let disclaimer_second = tr(
            self.locale,
            "meeting-feedback.disclaimer.admin",
            "Your IT administrator may collect this data. ",
        );
        let privacy = tr(self.locale, "meeting-feedback.privacy", "Privacy statement");
        let issues = *self.issues();
        let (left_issues, right_issues) = issues.split_at(4);

        let theme = self.theme;
        div()
            .id("meeting-call-feedback-screen")
            .size_full()
            .flex()
            .items_end()
            .justify_center()
            .pb(px(19.))
            .bg(rgb(theme.color_rgb("feedbackSurface")))
            .font(crate::ui::theme::application_ui_font())
            .text_color(rgb(theme.color_rgb("feedbackText")))
            .child(
                div()
                    .w_full()
                    .max_w(px(576.))
                    .h(px(456.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(35.))
                            .flex_none()
                            .text_center()
                            .text_size(px(28.))
                            .line_height(px(34.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme.color_rgb("feedbackText")))
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(18.))
                            .h(px(81.))
                            .flex_none()
                            .flex()
                            .items_start()
                            .justify_center()
                            .gap(px(28.))
                            .ml(px(12.))
                            .child(self.rating_button(FeedbackRating::Poor, "👎", poor, cx))
                            .child(self.rating_button(FeedbackRating::Good, "👍", good, cx)),
                    )
                    .child(
                        div()
                            .mt(px(40.))
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(13.))
                            .child(
                                div()
                                    .w(px(172.))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.color_rgb("feedbackText")))
                                    .child(improve),
                            )
                            .child(self.category_button(
                                FeedbackTab::Video,
                                "VideoRegular",
                                video,
                                cx,
                            ))
                            .child(self.category_button(
                                FeedbackTab::ScreenSharing,
                                "ShareScreenStartRegular",
                                sharing,
                                cx,
                            ))
                            .child(self.category_button(
                                FeedbackTab::Audio,
                                "CallRegular",
                                audio,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .mt(px(7.))
                            .h(px(157.))
                            .flex_none()
                            .flex()
                            .gap(px(20.))
                            .pl(px(8.))
                            .child(div().w(px(278.)).flex().flex_col().gap(px(7.)).children(
                                left_issues.iter().map(|issue| self.issue_row(*issue, cx)),
                            ))
                            .child(div().w(px(270.)).flex().flex_col().gap(px(7.)).children(
                                right_issues.iter().map(|issue| self.issue_row(*issue, cx)),
                            )),
                    )
                    .child(div().flex_grow(1.))
                    .child(
                        div()
                            .h(px(28.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(rgb(theme.color_rgb("feedbackSecondaryText")))
                            .child(disclaimer)
                            .child(
                                div().flex().items_center().child(disclaimer_second).child(
                                    div()
                                        .id("meeting-feedback-privacy-link")
                                        .text_color(rgb(theme.color_rgb("feedbackFocus")))
                                        .cursor_pointer()
                                        .hover(|style| style.underline())
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.open_url(
                                                "https://privacy.microsoft.com/privacystatement",
                                            );
                                        }))
                                        .child(privacy),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(16.))
                            .w(px(580.))
                            .h(px(32.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(15.))
                            .child(
                                div()
                                    .id("meeting-feedback-ignore")
                                    .w(px(96.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(theme.color_rgb("feedbackBorder")))
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(|style| {
                                        style.bg(rgb(theme.color_rgb("feedbackSurfaceSelected")))
                                    })
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.close_action(MeetingFeedbackAction::Dismiss);
                                    }))
                                    .child(tr(self.locale, "meeting-feedback.ignore", "Skip")),
                            )
                            .child(
                                div()
                                    .id("meeting-feedback-submit")
                                    .w(px(155.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .bg(rgb(theme.color_rgb("feedbackAccent")))
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(|style| {
                                        style.bg(rgb(theme.color_rgb("feedbackAccentHover")))
                                    })
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.close_action(MeetingFeedbackAction::Submit);
                                    }))
                                    .child(tr(
                                        self.locale,
                                        "meeting-feedback.submit",
                                        "Send feedback",
                                    )),
                            ),
                    ),
            )
    }
}
