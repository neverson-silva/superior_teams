import ctypes
import json
import sys
import threading

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("GdkX11", "4.0")
from gi.repository import Gdk, GdkX11, Gio, GLib, Gtk


WINDOW_WIDTH = 440
TOP_MARGIN = 44
BOTTOM_MARGIN = 84
SIDE_MARGIN = 24
STACK_GAP = 10
windows = {}
providers = {}
application = None
output_lock = threading.Lock()

x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XMoveWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int]
x11.XRaiseWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
x11.XFlush.argtypes = [ctypes.c_void_p]
xdisplay = x11.XOpenDisplay(None)
if xdisplay is None:
    raise RuntimeError("could not connect to the XWayland display")


def emit(event, notification_id=None, **fields):
    value = {"event": event}
    if notification_id is not None:
        value["id"] = notification_id
    value.update(fields)
    with output_lock:
        sys.stdout.write(json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n")
        sys.stdout.flush()


def css_for(notice):
    background = notice["background"]
    border = notice["border"]
    text = notice["text"]
    muted = notice["muted"]
    accent = notice["brand"]
    input_bg = notice["input_background"]
    return f"""
    window {{ background: transparent; }}
    .toast {{ background: {background}; border: 1px solid {border}; border-radius: 14px; padding: 15px; }}
    .heading {{ color: {text}; font: 600 14px Sans; }}
    .muted {{ color: {muted}; font: 12px Sans; }}
    .body {{ color: {text}; font: 14px Sans; }}
    .avatar {{ color: {text}; background: {input_bg}; border-radius: 24px; font: 600 14px Sans; min-width: 46px; min-height: 46px; }}
    .action {{ color: {accent}; background: transparent; border: 1px solid {border}; border-radius: 8px; padding: 5px 9px; }}
    .reply {{ color: {text}; background: {input_bg}; border: 1px solid {border}; border-radius: 8px; padding: 5px 8px; }}
    .close {{ color: {muted}; background: transparent; border: none; min-width: 28px; min-height: 28px; padding: 0; }}
    """


def position_window(window, notice):
    surface = window.get_surface()
    if not isinstance(surface, GdkX11.X11Surface) or xdisplay is None:
        return False
    monitors = Gdk.Display.get_default().get_monitors()
    if monitors.get_n_items() == 0:
        return False
    monitor = monitors.get_item(0)
    geometry = monitor.get_geometry()
    width = max(1, window.get_width())
    height = max(1, window.get_height())
    notification_id = notice["id"]
    stack_distance = 0
    for existing_id, item in windows.items():
        if existing_id == notification_id:
            break
        stack_distance += max(1, item["window"].get_height()) + STACK_GAP
    position = notice["position"]
    if position == "top_center":
        x = geometry.x + (geometry.width - width) // 2
        y = geometry.y + TOP_MARGIN + stack_distance
    elif position == "top_left":
        x = geometry.x + SIDE_MARGIN
        y = geometry.y + TOP_MARGIN + stack_distance
    elif position == "top_right":
        x = geometry.x + geometry.width - width - SIDE_MARGIN
        y = geometry.y + TOP_MARGIN + stack_distance
    elif position == "bottom_left":
        x = geometry.x + SIDE_MARGIN
        y = geometry.y + geometry.height - height - BOTTOM_MARGIN - stack_distance
    elif position == "bottom_center":
        x = geometry.x + (geometry.width - width) // 2
        y = geometry.y + geometry.height - height - BOTTOM_MARGIN - stack_distance
    elif position == "bottom_right":
        x = geometry.x + geometry.width - width - SIDE_MARGIN
        y = geometry.y + geometry.height - height - BOTTOM_MARGIN - stack_distance
    else:
        return False
    if (
        x < geometry.x
        or x + width > geometry.x + geometry.width
        or y < geometry.y + TOP_MARGIN
        or y + height > geometry.y + geometry.height - BOTTOM_MARGIN
    ):
        return False
    x11.XMoveWindow(xdisplay, surface.get_xid(), x, y)
    x11.XRaiseWindow(xdisplay, surface.get_xid())
    x11.XFlush(xdisplay)
    return True


def close_notice(notification_id, user_action=False):
    item = windows.pop(notification_id, None)
    if item is None:
        return
    item["programmatic_close"] = True
    item["window"].close()
    provider = providers.pop(notification_id, None)
    if provider is not None:
        Gtk.StyleContext.remove_provider_for_display(Gdk.Display.get_default(), provider)
    if user_action:
        emit("closed", notification_id)


def update_timeout_pause(notification_id, item):
    paused = item["hovered"] or item["has_reply_text"]
    if paused != item["paused"]:
        item["paused"] = paused
        emit("timeout_paused", notification_id, paused=paused)


def show_notice(notice):
    notification_id = notice["id"]
    close_notice(notification_id)

    provider = Gtk.CssProvider()
    provider.load_from_data(css_for(notice).encode("utf-8"))
    Gtk.StyleContext.add_provider_for_display(
        Gdk.Display.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )
    providers[notification_id] = provider

    window = Gtk.ApplicationWindow(application=application)
    window.set_title("Superior Teams")
    window.set_decorated(False)
    window.set_resizable(False)
    window.set_focus_on_map(False)
    window.set_default_size(WINDOW_WIDTH, 100)

    item = {
        "window": window,
        "notice": notice,
        "programmatic_close": False,
        "hovered": False,
        "has_reply_text": False,
        "paused": False,
    }
    windows[notification_id] = item

    def on_close_request(_window):
        if not item["programmatic_close"]:
            windows.pop(notification_id, None)
            emit("closed", notification_id)
        return False

    window.connect("close-request", on_close_request)
    motion = Gtk.EventControllerMotion()

    def on_enter(_motion, _x, _y):
        item["hovered"] = True
        update_timeout_pause(notification_id, item)

    def on_leave(_motion):
        item["hovered"] = False
        update_timeout_pause(notification_id, item)

    motion.connect("enter", on_enter)
    motion.connect("leave", on_leave)
    window.add_controller(motion)

    card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    card.add_css_class("toast")

    header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    brand = Gtk.Label(label="Superior Teams")
    brand.add_css_class("heading")
    brand.set_xalign(0)
    brand.set_hexpand(True)
    close = Gtk.Button(label="×")
    close.add_css_class("close")
    close.connect("clicked", lambda *_: close_notice(notification_id, user_action=True))
    header.append(brand)
    header.append(close)

    message = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
    sender = notice.get("sender", "").strip()
    initials = "".join(part[0] for part in sender.split()[:2]).upper() or "ST"
    avatar = Gtk.Label(label=initials)
    avatar.add_css_class("avatar")
    details = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
    title = Gtk.Label(label=notice.get("title") or sender or "Superior Teams")
    title.add_css_class("heading")
    title.set_xalign(0)
    title.set_wrap(True)
    body = Gtk.Label(label=notice.get("body", ""))
    body.add_css_class("body")
    body.set_xalign(0)
    body.set_wrap(True)
    body.set_max_width_chars(54)
    details.append(title)
    details.append(body)
    message.append(avatar)
    message.append(details)
    open_gesture = Gtk.GestureClick()
    open_gesture.set_button(1)
    open_gesture.connect(
        "released",
        lambda *_: emit("action", notification_id, action="default"),
    )
    message.add_controller(open_gesture)

    card.append(header)
    card.append(message)

    actions = notice.get("actions", [])
    action_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    action_row.set_halign(Gtk.Align.END)
    for action, label in actions:
        if action == "reply":
            continue
        button = Gtk.Button(label=label)
        button.add_css_class("action")
        button.connect(
            "clicked",
            lambda _button, action_id=action: emit("action", notification_id, action=action_id),
        )
        action_row.append(button)
    if actions:
        card.append(action_row)

    if any(action == "reply" for action, _label in actions):
        reply_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        entry = Gtk.Entry()
        entry.set_placeholder_text(notice.get("reply_placeholder", ""))
        entry.set_hexpand(True)
        entry.add_css_class("reply")

        def on_reply_changed(field):
            item["has_reply_text"] = bool(field.get_text().strip())
            update_timeout_pause(notification_id, item)

        entry.connect("changed", on_reply_changed)
        reply_button = Gtk.Button(
            label=next(label for action, label in actions if action == "reply")
        )
        reply_button.add_css_class("action")

        def send_reply(_button):
            emit("action", notification_id, action="reply", reply=entry.get_text())

        reply_button.connect("clicked", send_reply)
        entry.connect("activate", lambda *_: send_reply(reply_button))
        reply_row.append(entry)
        reply_row.append(reply_button)
        card.append(reply_row)

    window.set_child(card)

    def after_map(_window):
        if position_window(window, notice):
            emit("shown", notification_id)
        else:
            windows.pop(notification_id, None)
            item["programmatic_close"] = True
            window.close()
            emit("failed", notification_id)
        return GLib.SOURCE_REMOVE

    window.connect("map", lambda *_: GLib.idle_add(after_map, window))
    window.present()


def handle_command(command):
    if command.get("command") == "show":
        show_notice(command["notice"])
    elif command.get("command") == "close":
        close_notice(command.get("id", ""))
    return GLib.SOURCE_REMOVE


def read_commands():
    for line in sys.stdin:
        try:
            command = json.loads(line)
        except (TypeError, ValueError):
            continue
        GLib.idle_add(handle_command, command)
    GLib.idle_add(application.release)
    GLib.idle_add(application.quit)


def on_activate(app):
    global application
    application = app
    app.hold()
    emit("ready")
    threading.Thread(target=read_commands, daemon=True).start()


application = Gtk.Application(
    application_id="com.superiorteams.SuperiorTeams.Notifications",
    flags=Gio.ApplicationFlags.NON_UNIQUE,
)
application.connect("activate", on_activate)
application.run([])
