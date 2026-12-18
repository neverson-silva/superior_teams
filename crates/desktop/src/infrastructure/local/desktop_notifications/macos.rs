use std::collections::HashMap;

use block2::{DynBlock, RcBlock};
use objc2::{DefinedClass, MainThreadMarker, define_class, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::*;
use tokio::sync::mpsc::UnboundedSender;

use crate::application::notifications::{DesktopEvent, Notice, NotificationAuthorization};

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = UnboundedSender<DesktopEvent>]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn respond(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            let action = response.actionIdentifier().to_string();
            // These immutable framework constants are initialized by UserNotifications.
            let event = unsafe {
                if action == UNNotificationDismissActionIdentifier.to_string() {
                    DesktopEvent::Closed(id)
                } else {
                    let reply = response.downcast_ref::<UNTextInputNotificationResponse>()
                        .map(|response| response.userText().to_string());
                    let action = if action == UNNotificationDefaultActionIdentifier.to_string() {
                        "default".to_owned()
                    } else {
                        action
                    };
                    DesktopEvent::Action { id, action, reply }
                }
            };
            let _ = self.ivars().send(event);
            done.call(());
        }
    }
);

pub(crate) struct DesktopNotifications {
    center: Option<Retained<UNUserNotificationCenter>>,
    _delegate: Retained<NotificationDelegate>,
    categories: HashMap<&'static str, Retained<UNNotificationCategory>>,
    events: UnboundedSender<DesktopEvent>,
}

impl DesktopNotifications {
    pub fn new(events: UnboundedSender<DesktopEvent>) -> Self {
        use objc2::AnyThread as _;
        let delegate = NotificationDelegate::alloc().set_ivars(events.clone());
        // SAFETY: NSObject's init returns the initialized delegate with its Rust sender.
        let delegate: Retained<NotificationDelegate> =
            unsafe { objc2::msg_send![super(delegate), init] };
        // UNUserNotificationCenter requires an application bundle identity.
        let bundle = NSBundle::mainBundle();
        let center = (bundle.bundlePath().to_string().ends_with(".app")
            && bundle.bundleIdentifier().is_some())
        .then(|| {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            center
        });
        Self {
            center,
            _delegate: delegate,
            categories: HashMap::new(),
            events,
        }
    }

    pub(crate) fn notification_authorization(
        &self,
    ) -> Option<tokio::sync::oneshot::Receiver<NotificationAuthorization>> {
        let center = self.center.as_ref()?;
        let (complete, authorization) = tokio::sync::oneshot::channel();
        let complete = std::sync::Mutex::new(Some(complete));
        let callback = RcBlock::new(move |settings: std::ptr::NonNull<UNNotificationSettings>| {
            // UserNotifications owns the settings object for the duration of this callback.
            let settings = unsafe { settings.as_ref() };
            let authorization = match settings.authorizationStatus() {
                UNAuthorizationStatus::NotDetermined => NotificationAuthorization::NotDetermined,
                UNAuthorizationStatus::Denied => NotificationAuthorization::Denied,
                UNAuthorizationStatus::Authorized
                | UNAuthorizationStatus::Provisional
                | UNAuthorizationStatus::Ephemeral => {
                    if settings.alertSetting() == UNNotificationSetting::Disabled
                        || settings.alertStyle() == UNAlertStyle::None
                    {
                        NotificationAuthorization::EnabledWithoutAlerts
                    } else {
                        NotificationAuthorization::Enabled
                    }
                }
                _ => NotificationAuthorization::NotDetermined,
            };
            if let Ok(mut complete) = complete.lock()
                && let Some(complete) = complete.take()
            {
                let _ = complete.send(authorization);
            }
        });
        center.getNotificationSettingsWithCompletionHandler(&callback);
        Some(authorization)
    }

    pub(crate) fn request_authorization(&self) -> Option<tokio::sync::oneshot::Receiver<bool>> {
        let center = self.center.as_ref()?;
        let (complete, decision) = tokio::sync::oneshot::channel();
        let complete = std::sync::Mutex::new(Some(complete));
        let callback = RcBlock::new(move |granted: objc2::runtime::Bool, error: *mut NSError| {
            if let Ok(mut complete) = complete.lock()
                && let Some(complete) = complete.take()
            {
                let _ = complete.send(granted.as_bool() && error.is_null());
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert
                | UNAuthorizationOptions::Sound
                | UNAuthorizationOptions::Badge,
            &callback,
        );
        Some(decision)
    }

    pub fn show(&mut self, notice: Notice) {
        let Some(center) = &self.center else {
            let _ = self.events.send(DesktopEvent::Closed(notice.id));
            return;
        };
        let category = match (
            notice.call,
            notice.actions.iter().any(|(key, _)| *key == "video"),
        ) {
            (true, true) => "superior-call-video",
            (true, false) => "superior-call-audio",
            _ => "superior-message",
        };
        let actions: Vec<Retained<UNNotificationAction>> = notice.actions.iter().map(|(key, title)| {
            let identifier = NSString::from_str(key);
            let title = NSString::from_str(title);
            if *key == "reply" {
                Retained::into_super(UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder(
                    &identifier, &title, UNNotificationActionOptions::empty(), &title, &NSString::from_str(""),
                ))
            } else {
                let options = if matches!(*key, "accept" | "video") { UNNotificationActionOptions::Foreground }
                    else if *key == "decline" { UNNotificationActionOptions::Destructive }
                    else { UNNotificationActionOptions::empty() };
                UNNotificationAction::actionWithIdentifier_title_options(&identifier, &title, options)
            }
        }).collect();
        let category_id = NSString::from_str(category);
        self.categories.insert(
            category,
            UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
                &category_id,
                &NSArray::from_retained_slice(&actions),
                &NSArray::new(),
                UNNotificationCategoryOptions::CustomDismissAction,
            ),
        );
        center.setNotificationCategories(&NSSet::from_retained_slice(
            &self.categories.values().cloned().collect::<Vec<_>>(),
        ));
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        content.setCategoryIdentifier(&category_id);
        if notice.sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notice.id),
            &content,
            None,
        );
        let events = self.events.clone();
        let id = notice.id;
        let completion = RcBlock::new(move |error: *mut NSError| {
            let event = if error.is_null() {
                DesktopEvent::Shown(id.clone())
            } else {
                DesktopEvent::Closed(id.clone())
            };
            let _ = events.send(event);
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&completion));
    }

    pub fn close(&mut self, id: &str) {
        if let Some(center) = &self.center {
            let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
            center.removePendingNotificationRequestsWithIdentifiers(&ids);
            center.removeDeliveredNotificationsWithIdentifiers(&ids);
        }
    }

    pub fn badge(&self, count: usize, _: Option<usize>, _: bool) {
        if let Some(mtm) = MainThreadMarker::new() {
            let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
            NSApplication::sharedApplication(mtm)
                .dockTile()
                .setBadgeLabel(label.as_deref());
        }
    }
}
