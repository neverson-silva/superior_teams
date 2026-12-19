//! Explicit debug-only fixture runner. It never constructs AppBackend, Auth,
//! a realtime endpoint, microphone, camera, presence writer or call history.
use super::incoming_call_notification::IncomingCallNotificationView;
use crate::{
    domain::incoming_call::{
        IncomingCallAction, IncomingCallKind, IncomingCallPhase, IncomingCallSnapshot,
    },
    ui::{
        i18n::Locale,
        theme::{Theme, ThemeVariant},
        windowing::incoming_call_surface::{IncomingSurface, notification_options},
    },
};
use gpui::{App, WindowHandle, prelude::*};
use std::{sync::Arc, time::Duration};

pub(crate) fn run(scenario: String) {
    gpui_platform::application().run(move |cx| open(cx, scenario));
}
fn open(cx: &mut App, scenario: String) {
    #[cfg(target_os = "macos")]
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(mtm)
            .setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Accessory);
    }
    let Some(options) = notification_options(cx, None) else {
        cx.quit();
        return;
    };
    let (actions, mut received) = tokio::sync::mpsc::unbounded_channel();
    let on_action: Arc<dyn Fn(IncomingCallAction)> = Arc::new(move |action| {
        let _ = actions.send(action);
    });
    let mode = scenario.clone();
    cx.spawn(async move |cx| {
        let window: WindowHandle<IncomingCallNotificationView> = cx
            .open_window(options, move |window, cx| {
                window.set_window_title("Superior Teams · Incoming call preview");
                let surface = IncomingSurface::configure(
                    window,
                    !mode.contains("no-glass"),
                    mode.contains("solid"),
                );
                eprintln!(
                    "[incoming-preview] backdrop={:?} reduce_motion={}",
                    surface.backdrop, surface.reduce_motion
                );
                let close_action = on_action.clone();
                window.on_window_should_close(cx, move |_, _| {
                    close_action(IncomingCallAction::Dismiss);
                    false
                });
                let data = IncomingCallSnapshot {
                    call_id: "development-fixture".into(),
                    caller_name: if mode.contains("long-name") {
                        "Alexandre de Oliveira e Albuquerque da Silva · Demonstração".into()
                    } else {
                        "Pessoa de demonstração".into()
                    },
                    subject: if mode.contains("meeting") {
                        "Revisão de produto · demonstração".into()
                    } else {
                        String::new()
                    },
                    kind: if mode.contains("meeting") {
                        IncomingCallKind::MeetingInvitation
                    } else if mode.contains("group") {
                        IncomingCallKind::GroupInvitation
                    } else {
                        IncomingCallKind::Direct
                    },
                    has_video_offer: !mode.contains("audio-only"),
                    ..Default::default()
                };
                cx.new(|_| {
                    IncomingCallNotificationView::new(
                        data,
                        Locale::PtBr,
                        Theme::from_variant_for_appearance(
                            ThemeVariant::Dark,
                            gpui::WindowAppearance::Dark,
                        ),
                        surface,
                        true,
                        on_action,
                    )
                })
            })
            .await
            .expect("open incoming preview");
        if ["cancel", "expired", "elsewhere"]
            .iter()
            .any(|event| scenario.contains(event))
        {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = window.update(cx, |view, _, cx| view.exit(cx));
        } else {
            while let Some(action) = received.recv().await {
                eprintln!("[incoming-preview] simulated_action={action:?}; network_actions=0");
                if scenario.contains("failure") && action != IncomingCallAction::Dismiss {
                    let _ = window.update(cx, |view, _, cx| {
                        let mut data = view.data.clone();
                        data.phase = IncomingCallPhase::Failed;
                        view.update_data(data, None, cx);
                    });
                } else {
                    let _ = window.update(cx, |view, _, cx| view.exit(cx));
                    break;
                }
            }
        }
        cx.background_executor().timer(Duration::from_secs(2)).await;
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}
