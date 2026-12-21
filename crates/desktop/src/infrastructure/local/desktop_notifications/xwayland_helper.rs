use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{self, Write},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use base64::Engine as _;
use gtk::{gdk, gio, glib, prelude::*};

mod banner;
mod gnome;
use banner::Banner;
use serde::Deserialize;

const WINDOW_WIDTH: i32 = 405;
const TOP_MARGIN: i32 = 44;
const BOTTOM_MARGIN: i32 = 84;
const SIDE_MARGIN: i32 = 24;
const STACK_GAP: i32 = 10;

#[derive(Deserialize)]
struct Notice {
    id: String,
    title: String,
    body: String,
    sender: String,
    avatar: Option<String>,
    #[serde(default)]
    preview_enabled: bool,
    #[serde(default)]
    is_message: bool,
    #[serde(default)]
    test_notice: bool,
    actions: Vec<(String, String)>,
    position: String,
    background: String,
    input_background: String,
    border: String,
    text: String,
    muted: String,
    reply_placeholder: String,
    #[serde(default)]
    incoming_label: String,
    #[serde(default)]
    dismiss_label: String,
    gnome_wait_ms: Option<u64>,
    #[serde(default)]
    call: bool,
}

fn is_incoming_call(notice: &Notice) -> bool {
    notice.call
        && notice
            .actions
            .iter()
            .any(|(action, _)| matches!(action.as_str(), "accept" | "video" | "decline"))
}

fn is_meeting_started(notice: &Notice) -> bool {
    notice.call
        && !is_incoming_call(notice)
        && notice
            .actions
            .iter()
            .any(|(action, _)| matches!(action.as_str(), "join" | "message"))
}

struct ActiveNotice {
    window: gtk::Window,
    provider: gtk::CssProvider,
    programmatic_close: Rc<Cell<bool>>,
    banner: Option<Rc<Banner>>,
    entry: Option<gtk::Entry>,
}

type Notices = Rc<RefCell<HashMap<String, ActiveNotice>>>;

pub(crate) fn run() {
    if gtk::init().is_err() || gdk::Display::default().is_none() {
        emit_event(
            "startup_failed",
            None,
            Some(serde_json::json!({"reason":"gtk_init"})),
        );
        return;
    }

    let notices = Notices::default();
    let policy = Rc::new(gnome::Policy::default());
    let weak_notices = Rc::downgrade(&notices);
    let weak_policy = Rc::downgrade(&policy);
    let reconcile = Rc::new(move || {
        let (Some(notices), Some(policy)) = (weak_notices.upgrade(), weak_policy.upgrade()) else {
            return;
        };
        reconcile_banners(&notices, &policy);
    });
    let policy_changed = reconcile.clone();
    if let Some(screen) = gdk::Screen::default() {
        screen.connect_monitors_changed(move |_| reconcile());
    }
    glib::MainContext::default().spawn_local(async move {
        let mut policy_started = false;
        if let Ok(stream) = gio::File::for_path("/proc/self/fd/0")
            .read_future(glib::Priority::DEFAULT)
            .await
        {
            let input = gio::DataInputStream::new(&stream);
            while let Ok(Some(line)) = input.read_line_future(glib::Priority::DEFAULT).await {
                if let Ok(command) = serde_json::from_slice::<serde_json::Value>(&line) {
                    if !policy_started && command["notice"]["gnome_wait_ms"].is_u64() {
                        policy_started = true;
                        policy.watch(policy_changed.clone());
                    }
                    handle_command(command, &notices, &policy);
                }
            }
        }
        gtk::main_quit();
    });

    emit_event("ready", None, None);
    gtk::main();
}

fn handle_command(command: serde_json::Value, notices: &Notices, policy: &gnome::Policy) {
    match command.get("command").and_then(serde_json::Value::as_str) {
        Some("show") => {
            let Some(value) = command.get("notice").cloned() else {
                emit_event(
                    "failed",
                    None,
                    Some(serde_json::json!({"reason":"missing_notice"})),
                );
                return;
            };
            match serde_json::from_value::<Notice>(value) {
                Ok(notice) => {
                    let id = notice.id.clone();
                    if let Err(reason) = show_notice(notice, notices, policy) {
                        emit_event(
                            "failed",
                            Some(&id),
                            Some(serde_json::json!({"reason":reason})),
                        );
                    }
                }
                Err(_) => emit_event(
                    "failed",
                    None,
                    Some(serde_json::json!({"reason":"invalid_notice"})),
                ),
            }
        }
        Some("close") => {
            if let Some(id) = command.get("id").and_then(serde_json::Value::as_str) {
                let banner = notices
                    .borrow()
                    .get(id)
                    .and_then(|notice| notice.banner.clone());
                if let Some(banner) = banner {
                    banner.dismiss();
                } else {
                    close_notice(notices, id);
                }
            }
        }
        Some("reply_failed") => {
            if let Some(id) = command["id"].as_str()
                && let Some(notice) = notices.borrow().get(id)
                && let Some(entry) = &notice.entry
            {
                if let Some(banner) = &notice.banner {
                    banner.set_submitted(false);
                    entry.set_editable(true);
                }
                entry.set_icon_from_icon_name(
                    gtk::EntryIconPosition::Secondary,
                    Some("dialog-warning-symbolic"),
                );
                entry.set_icon_tooltip_text(
                    gtk::EntryIconPosition::Secondary,
                    command["issue"].as_str(),
                );
            }
        }
        Some("gnome_quiet") => {
            policy
                .app_quiet
                .set(command["quiet"].as_bool().unwrap_or(false));
            reconcile_banners(notices, policy);
        }
        _ => {}
    }
}

fn show_notice(
    notice: Notice,
    notices: &Notices,
    policy: &gnome::Policy,
) -> Result<(), &'static str> {
    if notices.borrow().contains_key(&notice.id) {
        return Ok(());
    }
    if notice.gnome_wait_ms.is_some() && !notices.borrow().is_empty() {
        return Err("gnome_slot_busy");
    }
    if notice.gnome_wait_ms == Some(0) {
        emit_event("finished", Some(&notice.id), None);
        return Ok(());
    }
    let incoming_call = is_incoming_call(&notice);
    let meeting_started = is_meeting_started(&notice);
    let target_width = if incoming_call {
        crate::ui::meeting::incoming_call_notification::INCOMING_NOTIFICATION_WIDTH as i32
    } else if meeting_started {
        crate::ui::notifications::MEETING_TOAST_WIDTH as i32
    } else {
        WINDOW_WIDTH
    };
    let target_height = if incoming_call {
        Some(crate::ui::meeting::incoming_call_notification::INCOMING_NOTIFICATION_HEIGHT as i32)
    } else if meeting_started {
        None
    } else {
        (notice.is_message
            && notice.preview_enabled
            && notice.actions.iter().any(|(action, _)| action == "reply"))
        .then_some(crate::ui::notifications::NOTIFICATION_CARD_HEIGHT as i32)
    };
    let corner_radius = if incoming_call {
        crate::ui::meeting::incoming_call_notification::INCOMING_CARD_RADIUS as i32
    } else if meeting_started {
        crate::ui::notifications::MEETING_TOAST_RADIUS as i32
    } else {
        14
    };
    let banner_ref = Rc::new(RefCell::new(Weak::<Banner>::new()));

    let screen = gdk::Screen::default().ok_or("screen_unavailable")?;
    let provider = gtk::CssProvider::new();
    let css = if incoming_call {
        incoming_call_css()
    } else if meeting_started {
        meeting_started_css()
    } else {
        css_for(&notice)
    };
    provider
        .load_from_data(css.as_bytes())
        .map_err(|_| "invalid_notification_style")?;
    gtk::StyleContext::add_provider_for_screen(
        &screen,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Superior Teams");
    window.set_decorated(false);
    window.set_resizable(false);
    window.set_default_size(target_width, target_height.unwrap_or(100));
    window.set_position(gtk::WindowPosition::None);
    window.set_app_paintable(true);
    window.set_focus_on_map(false);
    window.set_keep_above(true);
    window.set_skip_taskbar_hint(true);
    window.set_skip_pager_hint(true);
    window.set_type_hint(gdk::WindowTypeHint::Notification);
    if let Some(visual) = screen.rgba_visual() {
        window.set_visual(Some(&visual));
    }
    window.style_context().add_class("toast-window");

    let programmatic_close = Rc::new(Cell::new(false));
    let has_reply_text = Rc::new(Cell::new(false));
    let hovered = Rc::new(Cell::new(false));
    let paused = Rc::new(Cell::new(false));
    let close_state = programmatic_close.clone();
    let close_id = notice.id.clone();
    let lifecycle = banner_ref.clone();
    window.connect_delete_event(move |_, _| {
        if !close_state.get() {
            if let Some(banner) = lifecycle.borrow().upgrade() {
                banner.dismiss();
                return glib::Propagation::Stop;
            }
            emit_event("closed", Some(&close_id), None);
        }
        gtk::glib::Propagation::Proceed
    });

    let mut reply_entry_widget = None;
    let card = if incoming_call {
        build_incoming_call_card(&notice, &banner_ref)
    } else if meeting_started {
        build_meeting_started_card(&notice, &banner_ref)
    } else {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
        card.style_context().add_class("toast-card");

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let brand_icon = gtk::Image::new();
        if let Ok(pixbuf) =
            gtk::gdk_pixbuf::Pixbuf::from_file(crate::ui::assets::asset_path("app-icon.png"))
            && let Some(icon) = pixbuf.scale_simple(18, 18, gtk::gdk_pixbuf::InterpType::Bilinear)
        {
            brand_icon.set_from_pixbuf(Some(&icon));
        }
        brand_icon.set_size_request(18, 18);
        brand_icon.style_context().add_class("app-icon");
        let brand = gtk::Label::new(Some("Superior Teams"));
        brand.style_context().add_class("heading");
        brand.set_xalign(0.0);
        brand.set_hexpand(true);
        let close = gtk::Button::new();
        let close_icon = gtk::Image::from_file(crate::ui::assets::asset_path(
            "fluent/DismissRegular-dark.svg",
        ));
        close.set_image(Some(&close_icon));
        close.set_always_show_image(true);
        close.set_focus_on_click(false);
        close.style_context().add_class("close");
        let close_id = notice.id.clone();
        let lifecycle = banner_ref.clone();
        close.connect_clicked(move |_| {
            if let Some(banner) = lifecycle.borrow().upgrade() {
                banner.dismiss();
            } else {
                emit_event("closed", Some(&close_id), None);
            }
        });
        header.pack_end(&close, false, false, 0);
        let more_actions = notice
            .actions
            .iter()
            .filter(|(action, _)| matches!(action.as_str(), "read" | "hide"))
            .collect::<Vec<_>>();
        if !more_actions.is_empty() {
            let more = gtk::Button::new();
            let more_icon = gtk::Image::from_file(crate::ui::assets::asset_path(
                "fluent/MoreHorizontalRegular-dark.svg",
            ));
            more.set_image(Some(&more_icon));
            more.set_always_show_image(true);
            more.style_context().add_class("more");
            let menu = gtk::Menu::new();
            menu.style_context().add_class("notification-menu");
            for (action, label) in more_actions {
                let item = gtk::MenuItem::with_label(label);
                item.style_context().add_class("notification-menu-item");
                let action_id = notice.id.clone();
                let action_name = action.clone();
                item.connect_activate(move |_| emit_action(&action_id, action_name.clone(), None));
                menu.append(&item);
            }
            menu.show_all();
            let popup = menu.clone();
            more.connect_clicked(move |_| popup.popup_easy(0, gtk::current_event_time()));
            header.pack_end(&more, false, false, 0);
        }
        header.pack_start(&brand_icon, false, false, 0);
        header.pack_start(&brand, true, true, 0);

        let message = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let initials = notice
            .sender
            .split_whitespace()
            .take(2)
            .filter_map(|part| part.chars().next())
            .flat_map(char::to_uppercase)
            .collect::<String>();
        let avatar = avatar_widget(&notice, &initials, 48);
        let details = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let sender = if notice.sender.trim().is_empty() {
            if notice.title.trim().is_empty() {
                "Superior Teams"
            } else {
                notice.title.as_str()
            }
        } else {
            notice.sender.as_str()
        };
        let title_text = if notice.call && !notice.preview_enabled {
            notice.title.as_str()
        } else {
            sender
        };
        let title = gtk::Label::new(Some(title_text));
        title.style_context().add_class("heading");
        title.set_xalign(0.0);
        title.set_line_wrap(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let context_text = (notice.is_message
            && notice.preview_enabled
            && !notice.title.trim().is_empty()
            && !notice.title.trim().eq_ignore_ascii_case(sender.trim()))
        .then(|| notice.title.clone());
        if let Some(context) = context_text {
            let conversation = gtk::Label::new(Some(&context));
            conversation.style_context().add_class("muted");
            conversation.set_xalign(0.0);
            conversation.set_ellipsize(gtk::pango::EllipsizeMode::End);
            details.pack_start(&conversation, false, false, 0);
        }
        let body = gtk::Label::new(Some(&notice.body));
        body.style_context().add_class("body");
        body.set_xalign(0.0);
        body.set_line_wrap(true);
        body.set_ellipsize(gtk::pango::EllipsizeMode::End);
        body.set_max_width_chars(38);
        body.set_lines(3);
        details.pack_start(&title, false, false, 0);
        details.pack_start(&body, false, false, 0);
        message.pack_start(&avatar, false, false, 0);
        message.pack_start(&details, true, true, 0);

        let click = gtk::EventBox::new();
        click.add_events(gdk::EventMask::BUTTON_PRESS_MASK);
        click.add(&message);
        let click_id = notice.id.clone();
        click.connect_button_press_event(move |_, _| {
            emit_action(&click_id, "default", None);
            gtk::glib::Propagation::Proceed
        });

        card.pack_start(&header, false, false, 0);
        card.pack_start(&click, false, false, 0);
        if target_height.is_some() {
            let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
            card.pack_start(&spacer, true, true, 0);
        }

        let actions = notice
            .actions
            .iter()
            .filter(|(action, _)| notice.call && action != "reply")
            .collect::<Vec<_>>();
        if !actions.is_empty() {
            let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            action_row.set_halign(gtk::Align::End);
            for (action, label) in actions {
                let button = gtk::Button::with_label(label);
                button.style_context().add_class("action");
                let action_id = notice.id.clone();
                let action_name = action.clone();
                button.connect_clicked(move |_| emit_action(&action_id, action_name.clone(), None));
                action_row.pack_start(&button, false, false, 0);
            }
            card.pack_start(&action_row, false, false, 0);
        }

        if notice.actions.iter().any(|(action, _)| action == "reply") {
            let reply_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some(&notice.reply_placeholder));
            entry.set_hexpand(true);
            entry.style_context().add_class("reply");
            let reply_label = notice
                .actions
                .iter()
                .find(|(action, _)| action == "reply")
                .map(|(_, label)| label.as_str())
                .unwrap_or("Reply");
            let reply_button = gtk::Button::new();
            let send_icon =
                gtk::Image::from_file(crate::ui::assets::asset_path("fluent/SendRegular-dark.svg"));
            reply_button.set_image(Some(&send_icon));
            reply_button.set_always_show_image(true);
            reply_button.set_tooltip_text(Some(reply_label));
            reply_button.style_context().add_class("reply-send");

            let pause_id = notice.id.clone();
            let reply_text = has_reply_text.clone();
            let hover_state = hovered.clone();
            let pause_state = paused.clone();
            let lifecycle = banner_ref.clone();
            entry.connect_changed(move |entry| {
                entry.set_icon_from_icon_name(gtk::EntryIconPosition::Secondary, None);
                if let Some(banner) = lifecycle.borrow().upgrade() {
                    banner.draft(!entry.text().is_empty());
                    return;
                }
                reply_text.set(!entry.text().trim().is_empty());
                update_timeout_pause(&pause_id, &hover_state, &reply_text, &pause_state);
            });

            let lifecycle = banner_ref.clone();
            entry.connect_has_focus_notify(move |entry| {
                if let Some(banner) = lifecycle.borrow().upgrade() {
                    banner.focus(entry.has_focus());
                }
            });
            if notice.gnome_wait_ms.is_some() {
                let toplevel = window.downgrade();
                let lifecycle = banner_ref.clone();
                entry.connect_button_press_event(move |entry, event| {
                    if event.button() == 1
                        && let Some(window) = toplevel.upgrade()
                    {
                        if let Some(banner) = lifecycle.borrow().upgrade() {
                            banner.focus(true);
                        }
                        window.set_accept_focus(true);
                        window.set_focus_on_map(true);
                        window.set_type_hint(gdk::WindowTypeHint::Normal);
                        window.present_with_time(event.time());
                        window.set_focus(Some(entry));
                        entry.grab_focus();
                    }
                    glib::Propagation::Proceed
                });
            }
            let lifecycle = banner_ref.clone();
            let reply_id = notice.id.clone();
            let send_reply = Rc::new(move |entry: &gtk::Entry| {
                let text = entry.text();
                if text.trim().is_empty() {
                    return;
                }
                if let Some(banner) = lifecycle.borrow().upgrade() {
                    if banner.set_submitted(true) {
                        return;
                    }
                    entry.set_editable(false);
                }
                emit_action(&reply_id, "reply", Some(text.to_string()));
            });
            let reply_entry = entry.clone();
            let send_click = send_reply.clone();
            reply_button.connect_clicked(move |_| send_click(&reply_entry));
            entry.connect_activate(move |entry| send_reply(entry));
            reply_entry_widget = Some(entry.clone());

            reply_row.pack_start(&entry, true, true, 0);
            reply_row.pack_start(&reply_button, false, false, 0);
            card.pack_start(&reply_row, false, false, 0);
        }
        card
    };

    window.add_events(
        gdk::EventMask::ENTER_NOTIFY_MASK
            | gdk::EventMask::LEAVE_NOTIFY_MASK
            | gdk::EventMask::POINTER_MOTION_MASK,
    );
    let pause_on_hover = !notice.test_notice;
    let lifecycle = banner_ref.clone();
    window.connect_motion_notify_event(move |_, _| {
        if let Some(banner) = lifecycle.borrow().upgrade() {
            banner.hover(true);
        }
        glib::Propagation::Proceed
    });
    let hover_id = notice.id.clone();
    let hover_state = hovered.clone();
    let reply_state = has_reply_text.clone();
    let pause_state = paused.clone();
    let lifecycle = banner_ref.clone();
    let pause_hover = pause_on_hover;
    window.connect_enter_notify_event(move |_, event| {
        if event.detail() == gdk::NotifyType::Inferior {
            return glib::Propagation::Proceed;
        }
        if let Some(banner) = lifecycle.borrow().upgrade() {
            banner.hover(true);
            return glib::Propagation::Proceed;
        }
        if !pause_hover {
            return glib::Propagation::Proceed;
        }
        hover_state.set(true);
        update_timeout_pause(&hover_id, &hover_state, &reply_state, &pause_state);
        gtk::glib::Propagation::Proceed
    });
    let leave_id = notice.id.clone();
    let hover_state = hovered;
    let reply_state = has_reply_text;
    let pause_state = paused;
    let lifecycle = banner_ref.clone();
    let pause_hover = pause_on_hover;
    window.connect_leave_notify_event(move |_, event| {
        if event.detail() == gdk::NotifyType::Inferior {
            return glib::Propagation::Proceed;
        }
        if let Some(banner) = lifecycle.borrow().upgrade() {
            banner.hover(false);
            return glib::Propagation::Proceed;
        }
        if !pause_hover {
            return glib::Propagation::Proceed;
        }
        hover_state.set(false);
        update_timeout_pause(&leave_id, &hover_state, &reply_state, &pause_state);
        gtk::glib::Propagation::Proceed
    });

    if let Some(wait_ms) = notice.gnome_wait_ms {
        let weak = Rc::downgrade(notices);
        let id = notice.id.clone();
        let banner = Banner::new(
            id.clone(),
            window.clone(),
            card,
            Duration::from_millis(wait_ms.min(35_000)),
            notice.call,
            !notice.test_notice,
            target_width,
            target_height,
            corner_radius,
            move || {
                if let Some(notices) = weak.upgrade() {
                    close_notice(&notices, &id);
                }
                emit_event("finished", Some(&id), None);
            },
        );
        banner_ref.replace(Rc::downgrade(&banner));
        notices.borrow_mut().insert(
            notice.id.clone(),
            ActiveNotice {
                window,
                provider,
                programmatic_close,
                banner: Some(banner.clone()),
                entry: reply_entry_widget,
            },
        );
        emit_event("accepted", Some(&notice.id), None);
        reconcile_banner(&banner, policy);
        return Ok(());
    }

    window.add(&card);
    let map_id = notice.id.clone();
    let map_position = notice.position.clone();
    let stack_index = notices.borrow().len();
    let map_close_state = programmatic_close.clone();
    let map_notices = Rc::downgrade(notices);
    window.connect_map(move |window| {
        if place_window(window, &map_position, stack_index) {
            emit_event("shown", Some(&map_id), None);
        } else {
            map_close_state.set(true);
            if let Some(notices) = map_notices.upgrade() {
                close_notice(&notices, &map_id);
            }
            emit_event(
                "failed",
                Some(&map_id),
                Some(serde_json::json!({"reason":"placement"})),
            );
        }
    });

    notices.borrow_mut().insert(
        notice.id,
        ActiveNotice {
            window: window.clone(),
            provider,
            programmatic_close,
            banner: None,
            entry: reply_entry_widget,
        },
    );
    window.show_all();
    Ok(())
}

fn build_incoming_call_card(notice: &Notice, banner_ref: &Rc<RefCell<Weak<Banner>>>) -> gtk::Box {
    let avatar_size = crate::ui::meeting::incoming_call_notification::INCOMING_AVATAR_SIZE as i32;
    let private = !notice.preview_enabled || notice.sender.trim().is_empty();
    let incoming_title = if notice.incoming_label.trim().is_empty() {
        "Chamada recebida"
    } else {
        notice.incoming_label.as_str()
    };
    let dismiss_label = if notice.dismiss_label.trim().is_empty() {
        "Dispensar notificação"
    } else {
        notice.dismiss_label.as_str()
    };
    let caller_name = if private {
        incoming_title
    } else {
        notice.sender.as_str()
    };
    let initials = caller_name
        .split_whitespace()
        .take(2)
        .filter_map(|part| part.chars().next())
        .flat_map(char::to_uppercase)
        .collect::<String>();

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.style_context().add_class("incoming-call-card");

    let overlay = gtk::Overlay::new();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_margin_top(22);
    content.set_margin_bottom(18);
    content.set_margin_start(22);
    content.set_margin_end(22);
    content.set_halign(gtk::Align::Fill);

    let title_label = gtk::Label::new(Some(incoming_title));
    title_label.style_context().add_class("incoming-title");
    title_label.set_halign(gtk::Align::Center);
    content.pack_start(&title_label, false, false, 0);

    let avatar = incoming_avatar_widget(notice, &initials, private, avatar_size);
    avatar.set_halign(gtk::Align::Center);
    avatar.set_margin_top(18);
    content.pack_start(&avatar, false, false, 0);

    let name_label = gtk::Label::new(Some(caller_name));
    name_label.style_context().add_class("incoming-name");
    name_label.set_halign(gtk::Align::Center);
    name_label.set_justify(gtk::Justification::Center);
    name_label.set_line_wrap(true);
    name_label.set_lines(2);
    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name_label.set_margin_top(10);
    content.pack_start(&name_label, false, false, 0);

    if !notice.body.trim().is_empty() {
        let context_label = gtk::Label::new(Some(&notice.body));
        context_label.style_context().add_class("incoming-context");
        context_label.set_halign(gtk::Align::Center);
        context_label.set_justify(gtk::Justification::Center);
        context_label.set_line_wrap(true);
        context_label.set_lines(2);
        context_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        context_label.set_margin_top(4);
        content.pack_start(&context_label, false, false, 0);
    }

    if !private
        && !notice.title.trim().is_empty()
        && !notice.title.trim().eq_ignore_ascii_case(caller_name.trim())
    {
        let subject_label = gtk::Label::new(Some(&notice.title));
        subject_label.style_context().add_class("incoming-subject");
        subject_label.set_halign(gtk::Align::Center);
        subject_label.set_justify(gtk::Justification::Center);
        subject_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        subject_label.set_margin_top(2);
        content.pack_start(&subject_label, false, false, 0);
    }

    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.pack_start(&spacer, true, true, 0);

    let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    action_row.set_halign(gtk::Align::Center);
    action_row.set_valign(gtk::Align::End);
    action_row.set_margin_top(14);
    for (action, label) in notice
        .actions
        .iter()
        .filter(|(action, _)| matches!(action.as_str(), "video" | "accept" | "decline"))
    {
        let icon_name = match action.as_str() {
            "video" => "fluent/VideoRegular-dark.svg",
            "decline" => "fluent/CallEndRegular-dark.svg",
            _ => "fluent/CallRegular-dark.svg",
        };
        let circle_class = if action == "decline" {
            "incoming-action-decline"
        } else {
            "incoming-action-accept"
        };

        let item = gtk::Box::new(gtk::Orientation::Vertical, 7);
        item.set_size_request(88, -1);
        item.set_halign(gtk::Align::Center);

        let button = gtk::Button::new();
        button.style_context().add_class("incoming-action-btn");
        button.style_context().add_class(circle_class);
        button.set_halign(gtk::Align::Center);
        button.set_focus_on_click(false);
        button.set_tooltip_text(Some(label));
        if let Some(icon) = load_fluent_icon(icon_name, 22) {
            button.set_image(Some(&icon));
            button.set_always_show_image(true);
        }
        let action_id = notice.id.clone();
        let action_name = action.clone();
        button.connect_clicked(move |_| emit_action(&action_id, action_name.clone(), None));

        let label_widget = gtk::Label::new(Some(label));
        label_widget
            .style_context()
            .add_class("incoming-action-label");
        label_widget.set_halign(gtk::Align::Center);
        label_widget.set_justify(gtk::Justification::Center);
        label_widget.set_line_wrap(true);
        label_widget.set_max_width_chars(12);
        label_widget.set_size_request(88, 32);
        label_widget.set_valign(gtk::Align::Start);

        item.pack_start(&button, false, false, 0);
        item.pack_start(&label_widget, false, false, 0);
        action_row.pack_start(&item, false, false, 0);
    }
    content.pack_start(&action_row, false, false, 0);

    overlay.add(&content);

    let close = gtk::Button::new();
    close.style_context().add_class("incoming-close");
    close.set_halign(gtk::Align::Start);
    close.set_valign(gtk::Align::Start);
    close.set_margin_start(11);
    close.set_margin_top(10);
    close.set_focus_on_click(false);
    close.set_tooltip_text(Some(dismiss_label));
    if let Some(icon) = load_fluent_icon("fluent/DismissRegular-dark.svg", 14) {
        close.set_image(Some(&icon));
        close.set_always_show_image(true);
    }
    let close_id = notice.id.clone();
    let lifecycle = banner_ref.clone();
    close.connect_clicked(move |_| {
        if let Some(banner) = lifecycle.borrow().upgrade() {
            banner.dismiss();
        } else {
            emit_event("closed", Some(&close_id), None);
        }
    });
    overlay.add_overlay(&close);

    card.pack_start(&overlay, true, true, 0);
    card
}

fn load_fluent_icon(asset: &str, size: i32) -> Option<gtk::Image> {
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(
        crate::ui::assets::asset_path(asset),
        size,
        size,
        true,
    )
    .ok()?;
    Some(gtk::Image::from_pixbuf(Some(&pixbuf)))
}

fn incoming_avatar_widget(
    notice: &Notice,
    initials: &str,
    private: bool,
    size: i32,
) -> gtk::Widget {
    if !private
        && let Some(pixbuf) = notice
            .avatar
            .as_deref()
            .and_then(|source| load_avatar_pixbuf(source, size))
    {
        return circular_pixbuf_widget(pixbuf, size);
    }
    let circle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    circle.style_context().add_class("incoming-avatar");
    circle.set_size_request(size, size);
    circle.set_valign(gtk::Align::Center);
    circle.set_halign(gtk::Align::Center);
    if private {
        if let Some(icon) = load_fluent_icon("fluent/PersonRegular-dark.svg", 38) {
            icon.set_halign(gtk::Align::Center);
            icon.set_valign(gtk::Align::Center);
            circle.pack_start(&icon, true, true, 0);
        }
    } else {
        let label = gtk::Label::new(Some(if initials.is_empty() { "ST" } else { initials }));
        label.style_context().add_class("incoming-avatar-initials");
        label.set_halign(gtk::Align::Center);
        label.set_valign(gtk::Align::Center);
        circle.pack_start(&label, true, true, 0);
    }
    circle.upcast()
}

fn circular_pixbuf_widget(pixbuf: gtk::gdk_pixbuf::Pixbuf, size: i32) -> gtk::Widget {
    let radius = f64::from(size) / 2.;
    let drawing = gtk::DrawingArea::new();
    drawing.set_size_request(size, size);
    drawing.set_valign(gtk::Align::Center);
    drawing.style_context().add_class("avatar-image");
    drawing.connect_draw(move |_, context| {
        context.arc(radius, radius, radius, 0., std::f64::consts::TAU);
        context.clip();
        gtk::gdk::prelude::GdkContextExt::set_source_pixbuf(context, &pixbuf, 0., 0.);
        let _ = context.paint();
        glib::Propagation::Proceed
    });
    drawing.upcast()
}

fn avatar_widget(notice: &Notice, initials: &str, size: i32) -> gtk::Widget {
    if let Some(pixbuf) = notice
        .avatar
        .as_deref()
        .and_then(|source| load_avatar_pixbuf(source, size))
    {
        circular_pixbuf_widget(pixbuf, size)
    } else {
        let label = gtk::Label::new(Some(if initials.is_empty() { "ST" } else { initials }));
        label.style_context().add_class("avatar");
        label.set_valign(gtk::Align::Center);
        label.upcast()
    }
}

fn load_avatar_pixbuf(source: &str, size: i32) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let source = source.trim();
    if source.starts_with("http://") || source.starts_with("https://") {
        // The helper must never block on a network request. Only cached local
        // files and already-materialized data URIs are eligible here.
        return None;
    }
    if let Some((metadata, encoded)) = source.split_once(',')
        && metadata.starts_with("data:")
        && metadata
            .split(';')
            .any(|part| part.eq_ignore_ascii_case("base64"))
    {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .ok()?;
        if bytes.len() > 2 * 1024 * 1024 {
            return None;
        }
        let loader = gtk::gdk_pixbuf::PixbufLoader::new();
        loader.write(&bytes).ok()?;
        loader.close().ok()?;
        return loader
            .pixbuf()
            .and_then(|pixbuf| square_avatar_pixbuf(pixbuf, size));
    }

    let path = url::Url::parse(source)
        .ok()
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .unwrap_or_else(|| PathBuf::from(crate::ui::chat::resolve_chat_asset_path(source)));
    gtk::gdk_pixbuf::Pixbuf::from_file(path)
        .ok()
        .and_then(|pixbuf| square_avatar_pixbuf(pixbuf, size))
}

fn square_avatar_pixbuf(
    pixbuf: gtk::gdk_pixbuf::Pixbuf,
    size: i32,
) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let width = pixbuf.width();
    let height = pixbuf.height();
    if width <= 0 || height <= 0 || size <= 0 {
        return None;
    }
    let scale = f64::from(size) / f64::from(width.min(height));
    let scaled_width = (f64::from(width) * scale).ceil() as i32;
    let scaled_height = (f64::from(height) * scale).ceil() as i32;
    let scaled = pixbuf.scale_simple(
        scaled_width,
        scaled_height,
        gtk::gdk_pixbuf::InterpType::Bilinear,
    )?;
    let left = (scaled.width() - size) / 2;
    let top = (scaled.height() - size) / 2;
    Some(scaled.new_subpixbuf(left, top, size, size))
}

fn reconcile_banners(notices: &Notices, policy: &gnome::Policy) {
    let banners = notices
        .borrow()
        .values()
        .filter_map(|notice| notice.banner.clone())
        .collect::<Vec<_>>();
    for banner in banners {
        reconcile_banner(&banner, policy);
    }
}

fn reconcile_banner(banner: &Rc<Banner>, policy: &gnome::Policy) {
    let placement = if policy.app_quiet.get() && !banner.call {
        gnome::Placement::Wait
    } else {
        policy.placement()
    };
    banner.reconcile(placement, policy.animations_enabled());
}

fn close_notice(notices: &Notices, id: &str) {
    let Some(notice) = notices.borrow_mut().remove(id) else {
        return;
    };
    notice.programmatic_close.set(true);
    if notice.banner.is_some() {
        notice.window.hide();
        // The helper has removed its only live banner and will not use this
        // widget again. Explicit destruction also covers never-mapped windows.
        unsafe { notice.window.destroy() };
    } else {
        notice.window.close();
    }
    if let Some(screen) = gdk::Screen::default() {
        gtk::StyleContext::remove_provider_for_screen(&screen, &notice.provider);
    }
}

fn place_window(window: &gtk::Window, position: &str, stack_index: usize) -> bool {
    let Some(display) = gdk::Display::default() else {
        return false;
    };
    let Some(monitor) = display.primary_monitor() else {
        return false;
    };
    let geometry = monitor.geometry();
    let (width, height) = window.size();
    let stack_distance = (height.max(1) + STACK_GAP) * stack_index as i32;
    let x = match position {
        "top_center" | "bottom_center" => geometry.x() + (geometry.width() - width) / 2,
        "top_left" | "bottom_left" => geometry.x() + SIDE_MARGIN,
        "top_right" | "bottom_right" => geometry.x() + geometry.width() - width - SIDE_MARGIN,
        _ => return false,
    };
    let y = match position {
        "top_left" | "top_center" | "top_right" => geometry.y() + TOP_MARGIN + stack_distance,
        "bottom_left" | "bottom_center" | "bottom_right" => {
            geometry.y() + geometry.height() - height - BOTTOM_MARGIN - stack_distance
        }
        _ => return false,
    };
    if width <= 0
        || height <= 0
        || x < geometry.x()
        || x + width > geometry.x() + geometry.width()
        || y < geometry.y() + TOP_MARGIN
        || y + height > geometry.y() + geometry.height() - BOTTOM_MARGIN
    {
        return false;
    }
    window.move_(x, y);
    true
}

fn update_timeout_pause(
    id: &str,
    hovered: &Cell<bool>,
    has_reply_text: &Cell<bool>,
    paused: &Cell<bool>,
) {
    let next = hovered.get() || has_reply_text.get();
    if paused.replace(next) != next {
        emit_event(
            "timeout_paused",
            Some(id),
            Some(serde_json::json!({"paused":next})),
        );
    }
}

fn emit_action(id: &str, action: impl Into<String>, reply: Option<String>) {
    emit_event(
        "action",
        Some(id),
        Some(serde_json::json!({"action":action.into(),"reply":reply})),
    );
}

fn emit_event(event: &str, id: Option<&str>, fields: Option<serde_json::Value>) {
    let mut value = serde_json::json!({"event":event});
    if let Some(id) = id {
        value["id"] = serde_json::Value::String(id.to_owned());
    }
    if let Some(serde_json::Value::Object(fields)) = fields {
        for (key, field) in fields {
            value[key] = field;
        }
    }
    let stdout = io::stdout();
    let mut output = stdout.lock();
    let _ = serde_json::to_writer(&mut output, &value);
    let _ = output.write_all(b"\n");
    let _ = output.flush();
}

fn build_meeting_started_card(notice: &Notice, banner_ref: &Rc<RefCell<Weak<Banner>>>) -> gtk::Box {
    use crate::ui::notifications::{
        MEETING_TOAST_CIRCLE_SIZE, MEETING_TOAST_FOOTER_HEIGHT, MEETING_TOAST_ICON_SIZE,
    };
    let circle_size = MEETING_TOAST_CIRCLE_SIZE as i32;
    let icon_size = MEETING_TOAST_ICON_SIZE as i32;
    let footer_height = MEETING_TOAST_FOOTER_HEIGHT as i32;
    let dismiss_label = if notice.dismiss_label.trim().is_empty() {
        "Dispensar notificação"
    } else {
        notice.dismiss_label.as_str()
    };

    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.style_context().add_class("meeting-started-card");

    let overlay = gtk::Overlay::new();

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let header = gtk::Box::new(gtk::Orientation::Vertical, 3);
    header.set_margin_top(20);
    header.set_margin_bottom(4);
    header.set_margin_start(36);
    header.set_margin_end(36);

    let title_label = gtk::Label::new(Some(&notice.title));
    title_label.style_context().add_class("meeting-title");
    title_label.set_halign(gtk::Align::Center);
    title_label.set_justify(gtk::Justification::Center);
    title_label.set_line_wrap(true);
    title_label.set_lines(2);
    title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    header.pack_start(&title_label, false, false, 0);

    if !notice.body.trim().is_empty() {
        let subtitle_label = gtk::Label::new(Some(&notice.body));
        subtitle_label.style_context().add_class("meeting-subtitle");
        subtitle_label.set_halign(gtk::Align::Center);
        subtitle_label.set_justify(gtk::Justification::Center);
        subtitle_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        header.pack_start(&subtitle_label, false, false, 0);
    }
    body.pack_start(&header, false, false, 0);

    let circle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    circle.style_context().add_class("meeting-circle");
    circle.set_size_request(circle_size, circle_size);
    circle.set_halign(gtk::Align::Center);
    circle.set_valign(gtk::Align::Center);
    circle.set_margin_top(18);
    circle.set_margin_bottom(22);
    if let Some(icon) = load_fluent_icon("fluent/CalendarMonth24Regular-light.svg", icon_size) {
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        circle.pack_start(&icon, true, true, 0);
    }
    body.pack_start(&circle, false, false, 0);

    let btn_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    btn_row.set_homogeneous(true);

    let actions: Vec<_> = notice
        .actions
        .iter()
        .filter(|(action, _)| matches!(action.as_str(), "join" | "message"))
        .collect();
    for (index, (action, label)) in actions.iter().enumerate() {
        let icon_asset = if action == "join" {
            "fluent/Video20Filled-dark.svg"
        } else {
            "fluent/Chat24Filled-dark.svg"
        };
        let button = gtk::Button::new();
        button.style_context().add_class("meeting-action-btn");
        if index == 0 {
            button.style_context().add_class("meeting-action-first");
        }
        if index + 1 == actions.len() {
            button.style_context().add_class("meeting-action-last");
        }
        button.set_hexpand(true);
        button.set_vexpand(true);
        button.set_focus_on_click(false);

        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inner.set_halign(gtk::Align::Center);
        inner.set_valign(gtk::Align::Center);
        if let Some(icon) = load_fluent_icon(icon_asset, 18) {
            inner.pack_start(&icon, false, false, 0);
        }
        let label_widget = gtk::Label::new(Some(label));
        label_widget
            .style_context()
            .add_class("meeting-action-label");
        inner.pack_start(&label_widget, false, false, 0);
        button.add(&inner);

        let action_id = notice.id.clone();
        let action_name = (*action).clone();
        button.connect_clicked(move |_| emit_action(&action_id, action_name.clone(), None));
        btn_row.pack_start(&button, true, true, 0);
    }

    let footer = gtk::Overlay::new();
    footer.style_context().add_class("meeting-footer");
    footer.set_size_request(-1, footer_height);
    footer.add(&btn_row);
    if actions.len() > 1 {
        let divider = gtk::Box::new(gtk::Orientation::Vertical, 0);
        divider.style_context().add_class("meeting-footer-divider");
        divider.set_size_request(1, -1);
        divider.set_halign(gtk::Align::Center);
        divider.set_valign(gtk::Align::Fill);
        footer.add_overlay(&divider);
        footer.set_overlay_pass_through(&divider, true);
    }
    body.pack_end(&footer, false, false, 0);

    overlay.add(&body);

    let close = gtk::Button::new();
    close.style_context().add_class("meeting-close");
    close.set_halign(gtk::Align::Start);
    close.set_valign(gtk::Align::Start);
    close.set_margin_start(10);
    close.set_margin_top(10);
    close.set_focus_on_click(false);
    close.set_tooltip_text(Some(dismiss_label));
    if let Some(icon) = load_fluent_icon("fluent/Dismiss16Regular-dark.svg", 11) {
        close.set_image(Some(&icon));
        close.set_always_show_image(true);
    }
    let close_id = notice.id.clone();
    let lifecycle = banner_ref.clone();
    close.connect_clicked(move |_| {
        if let Some(banner) = lifecycle.borrow().upgrade() {
            banner.dismiss();
        } else {
            emit_event("closed", Some(&close_id), None);
        }
    });
    overlay.add_overlay(&close);

    card.pack_start(&overlay, true, true, 0);
    card
}

fn meeting_started_css() -> String {
    use crate::ui::notifications::{
        MEETING_TOAST_CIRCLE_BG, MEETING_TOAST_CIRCLE_SIZE, MEETING_TOAST_RADIUS,
        MEETING_TOAST_SOLID_BG, MEETING_TOAST_SUBTITLE_COLOR, MEETING_TOAST_TEXT_COLOR,
    };
    let radius = MEETING_TOAST_RADIUS as i32;
    let inner_radius = (radius - 1).max(0);
    let circle = MEETING_TOAST_CIRCLE_SIZE as i32;
    let circle_radius = circle / 2;
    format!(
        "window.toast-window {{ background-color: transparent; }}\
        .meeting-started-card {{ background-color: #{MEETING_TOAST_SOLID_BG:06x}; border: 1px solid rgba(255, 255, 255, 0.15); border-radius: {radius}px; box-shadow: 0 12px 32px rgba(0, 0, 0, 0.40); }}\
        .meeting-title {{ color: #{MEETING_TOAST_TEXT_COLOR:06x}; font: 600 14px Sans; }}\
        .meeting-subtitle {{ color: #{MEETING_TOAST_SUBTITLE_COLOR:06x}; font: 400 12px Sans; }}\
        .meeting-circle {{ background-color: #{MEETING_TOAST_CIRCLE_BG:06x}; border-radius: {circle_radius}px; min-width: {circle}px; min-height: {circle}px; }}\
        button.meeting-close {{ background-color: rgba(43, 38, 61, 0.45); background-image: none; border: 0; border-radius: 11px; min-width: 22px; min-height: 22px; padding: 0; box-shadow: none; -gtk-icon-shadow: none; -gtk-icon-effect: none; }}\
        button.meeting-close:hover {{ background-color: rgba(43, 38, 61, 0.65); background-image: none; }}\
        .meeting-footer {{ border-top: 1px solid rgba(255, 255, 255, 0.17); margin: 0; padding: 0; }}\
        .meeting-footer-divider {{ background-color: rgba(255, 255, 255, 0.17); min-width: 1px; }}\
        button.meeting-action-btn {{ background-color: transparent; background-image: none; border: 0; border-radius: 0; margin: 0; padding: 0; min-width: 0; min-height: 0; box-shadow: none; -gtk-icon-shadow: none; -gtk-icon-effect: none; }}\
        button.meeting-action-first {{ border-bottom-left-radius: {inner_radius}px; }}\
        button.meeting-action-last {{ border-bottom-right-radius: {inner_radius}px; }}\
        button.meeting-action-btn:hover {{ background-color: rgba(255, 255, 255, 0.10); background-image: none; }}\
        button.meeting-action-btn:active {{ background-color: rgba(255, 255, 255, 0.16); background-image: none; }}\
        .meeting-action-label {{ color: #{MEETING_TOAST_TEXT_COLOR:06x}; font: 500 13px Sans; }}"
    )
}

fn incoming_call_css() -> String {
    use crate::ui::meeting::incoming_call_notification::{
        INCOMING_ACCEPT_COLOR, INCOMING_ACTION_BUTTON_SIZE, INCOMING_AVATAR_BG,
        INCOMING_AVATAR_SIZE, INCOMING_CARD_RADIUS, INCOMING_DECLINE_COLOR, INCOMING_MUTED_COLOR,
        INCOMING_SOLID_BG, INCOMING_SUBJECT_COLOR, INCOMING_SUBTITLE_COLOR, INCOMING_TEXT_COLOR,
    };
    let radius = INCOMING_CARD_RADIUS as i32;
    let avatar = INCOMING_AVATAR_SIZE as i32;
    let avatar_radius = avatar / 2;
    let btn = INCOMING_ACTION_BUTTON_SIZE as i32;
    let btn_radius = btn / 2;
    format!(
        "window.toast-window {{ background-color: transparent; }}\
        .incoming-call-card {{ background-color: #{INCOMING_SOLID_BG:06x}; border: 1px solid rgba(255, 255, 255, 0.10); border-radius: {radius}px; box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45); }}\
        .incoming-title {{ color: #{INCOMING_MUTED_COLOR:06x}; font: 400 12px Sans; }}\
        .incoming-avatar {{ background-color: #{INCOMING_AVATAR_BG:06x}; border-radius: {avatar_radius}px; min-width: {avatar}px; min-height: {avatar}px; }}\
        .incoming-avatar-initials {{ color: #f5f1fc; font: 500 21px Sans; }}\
        .incoming-name {{ color: #ffffff; font: 600 15px Sans; }}\
        .incoming-context {{ color: #{INCOMING_SUBTITLE_COLOR:06x}; font: 400 12px Sans; }}\
        .incoming-subject {{ color: #{INCOMING_SUBJECT_COLOR:06x}; font: 400 11px Sans; }}\
        button.incoming-close {{ background-color: rgba(255, 255, 255, 0.07); background-image: none; border: 0; border-radius: 13px; min-width: 25px; min-height: 25px; padding: 0; box-shadow: none; -gtk-icon-shadow: none; -gtk-icon-effect: none; }}\
        button.incoming-close:hover {{ background-color: rgba(255, 255, 255, 0.15); background-image: none; }}\
        button.incoming-action-btn {{ background-image: none; border: 0; border-radius: {btn_radius}px; min-width: {btn}px; min-height: {btn}px; padding: 0; box-shadow: none; -gtk-icon-shadow: none; -gtk-icon-effect: none; }}\
        button.incoming-action-btn:hover {{ opacity: 0.85; }}\
        button.incoming-action-btn:active {{ opacity: 0.72; }}\
        button.incoming-action-accept {{ background-color: #{INCOMING_ACCEPT_COLOR:06x}; }}\
        button.incoming-action-decline {{ background-color: #{INCOMING_DECLINE_COLOR:06x}; }}\
        .incoming-action-label {{ color: #{INCOMING_TEXT_COLOR:06x}; font: 400 12px Sans; }}"
    )
}

fn css_for(notice: &Notice) -> String {
    format!(
        "window.toast-window {{ background-color: transparent; }}\
        .toast-card {{ background-color: {}; border: 1px solid {}; border-radius: 12px; padding: 14px; box-shadow: 0 8px 26px rgba(0, 0, 0, 0.32); }}\
        .heading {{ color: {}; font: 600 16px Sans; }}\
        .muted {{ color: {}; font: 12px Sans; }}\
        .body {{ color: {}; font: 14px Sans; }}\
        .app-icon {{ min-width: 18px; min-height: 18px; }}\
        .avatar {{ color: {}; background-color: {}; border-radius: 24px; font: 600 14px Sans; min-width: 48px; min-height: 48px; }}\
        button.action {{ color: {}; background-color: {}; background-image: none; border: 1px solid {}; border-radius: 8px; padding: 5px 9px; }}\
        .reply {{ color: {}; background-color: {}; border: 1px solid {}; border-radius: 8px; padding: 8px 10px; min-height: 24px; }}\
        button.reply-send {{ color: {}; background-color: {}; background-image: none; border: 0; border-radius: 8px; min-width: 38px; min-height: 38px; padding: 0; }}\
        button.reply-send:hover, button.action:hover, button.more:hover, button.close:hover, button.close:active {{ background-color: {}; background-image: none; }}\
        button.close, button.more {{ color: {}; background-color: transparent; background-image: none; border: none; min-width: 28px; min-height: 28px; padding: 0; font: 18px Sans; }}\
        button.close {{ box-shadow: none; -gtk-icon-shadow: none; -gtk-icon-effect: none; transition: none; }}\
        menu.notification-menu {{ color: {}; background-color: {}; border: 1px solid {}; border-radius: 8px; padding: 4px; }}\
        menuitem.notification-menu-item {{ color: {}; background-color: {}; border-radius: 5px; padding: 7px 10px; }}\
        menuitem.notification-menu-item:hover {{ color: {}; background-color: {}; }}",
        notice.background,
        notice.border,
        notice.text,
        notice.muted,
        notice.text,
        notice.text,
        notice.input_background,
        notice.text,
        notice.input_background,
        notice.border,
        notice.text,
        notice.input_background,
        notice.border,
        notice.text,
        notice.input_background,
        notice.input_background,
        notice.text,
        notice.text,
        notice.input_background,
        notice.border,
        notice.text,
        notice.input_background,
        notice.text,
        notice.input_background,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_uses_the_approved_notification_palette() {
        let css = css_for(&Notice {
            id: "style-test".into(),
            title: "Chat".into(),
            body: "Mensagem".into(),
            sender: "Ana".into(),
            avatar: None,
            preview_enabled: true,
            is_message: true,
            test_notice: false,
            actions: vec![("reply".into(), "Responder".into())],
            position: "top_center".into(),
            background: "#44468a".into(),
            input_background: "#353766".into(),
            border: "#54568f".into(),
            text: "#ffffff".into(),
            muted: "#ffffff".into(),
            reply_placeholder: "Envie uma resposta rápida".into(),
            incoming_label: String::new(),
            dismiss_label: String::new(),
            gnome_wait_ms: Some(10_000),
            call: false,
        });

        assert!(css.contains("background-color: #44468a"));
        assert!(css.contains("background-color: #353766"));
        assert!(css.contains("color: #ffffff"));
        assert!(css.contains("min-width: 48px; min-height: 48px"));
    }

    #[test]
    fn incoming_call_layout_is_distinct_from_meeting_and_message_banners() {
        let base = |call: bool, actions: Vec<(&str, &str)>| Notice {
            id: "test".into(),
            title: String::new(),
            body: "Está ligando para você".into(),
            sender: "Ana".into(),
            avatar: None,
            preview_enabled: true,
            is_message: !call,
            test_notice: false,
            actions: actions
                .into_iter()
                .map(|(a, l)| (a.to_owned(), l.to_owned()))
                .collect(),
            position: "top_center".into(),
            background: "#44468a".into(),
            input_background: "#353766".into(),
            border: "#54568f".into(),
            text: "#ffffff".into(),
            muted: "#ffffff".into(),
            reply_placeholder: String::new(),
            incoming_label: "Chamada recebida".into(),
            dismiss_label: "Dispensar notificação".into(),
            gnome_wait_ms: Some(20_000),
            call,
        };

        assert!(is_incoming_call(&base(
            true,
            vec![
                ("video", "Vídeo"),
                ("accept", "Áudio"),
                ("decline", "Recusar")
            ],
        )));
        assert!(!is_incoming_call(&base(
            true,
            vec![("join", "Entrar"), ("message", "Mensagem")],
        )));
        assert!(!is_incoming_call(&base(
            false,
            vec![("reply", "Responder")]
        )));

        let css = incoming_call_css();
        assert!(css.contains("background-color: #44468a"));
        assert!(css.contains("border-radius: 20px"));
        assert!(css.contains("background-color: #62c161"));
        assert!(css.contains("background-color: #df4a4f"));
        assert!(css.contains("min-width: 58px; min-height: 58px"));
        assert!(css.contains("min-width: 46px; min-height: 46px"));
    }

    #[test]
    fn meeting_started_layout_is_distinct_from_incoming_call_and_message_banners() {
        let base = |call: bool, actions: Vec<(&str, &str)>| Notice {
            id: "meeting-test".into(),
            title: "Daily - Finance & DX Platform".into(),
            body: "Gustavo Andrade Lemos iniciou a reunião".into(),
            sender: String::new(),
            avatar: None,
            preview_enabled: true,
            is_message: !call,
            test_notice: false,
            actions: actions
                .into_iter()
                .map(|(a, l)| (a.to_owned(), l.to_owned()))
                .collect(),
            position: "top_center".into(),
            background: "#44468a".into(),
            input_background: "#353766".into(),
            border: "#54568f".into(),
            text: "#ffffff".into(),
            muted: "#ffffff".into(),
            reply_placeholder: String::new(),
            incoming_label: String::new(),
            dismiss_label: "Dispensar notificação".into(),
            gnome_wait_ms: Some(20_000),
            call,
        };

        assert!(is_meeting_started(&base(
            true,
            vec![("join", "Entrar"), ("message", "Mensagem")],
        )));
        assert!(!is_meeting_started(&base(
            true,
            vec![
                ("video", "Vídeo"),
                ("accept", "Áudio"),
                ("decline", "Recusar")
            ],
        )));
        assert!(!is_meeting_started(&base(
            false,
            vec![("reply", "Responder")],
        )));

        let css = meeting_started_css();
        assert!(css.contains("background-color: #44468a"));
        assert!(css.contains("border-radius: 17px"));
        assert!(css.contains("min-width: 60px; min-height: 60px"));
        assert!(css.contains(".meeting-footer"));
        assert!(css.contains(".meeting-footer-divider"));
    }
}
