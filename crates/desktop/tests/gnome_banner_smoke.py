#!/usr/bin/env python3
"""Exercise the real GTK notification helper on an isolated GNOME session."""

import argparse
import json
import os
import queue
import re
import subprocess
import threading
import time
import unittest


def command(*args):
    return subprocess.check_output(args, text=True, timeout=5).strip()


def region():
    return command(
        "gdbus", "call", "--session", "--dest", "com.superiorteams.BannerRegion1",
        "--object-path", "/com/superiorteams/BannerRegion1",
        "--method", "com.superiorteams.BannerRegion1.GetState",
    )


def wait_until(predicate, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(0.03)
    raise AssertionError("Timed out waiting for the compositor state")


def native_banner():
    return command("notify-send", "-p", "-a", "Superior Teams validation",
                   "-t", "4000", "GNOME coexistence", "Native test banner")


def close_native(notification_id):
    command("gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications",
            "--object-path", "/org/freedesktop/Notifications",
            "--method", "org.freedesktop.Notifications.CloseNotification", notification_id)


class Helper:
    def __init__(self):
        self.process = subprocess.Popen(
            [options.binary, "--superior-teams-xwayland-notification-helper"],
            env={**os.environ, "GDK_BACKEND": "x11"},
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        )
        self.events = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        self.expect("ready")

    def read(self):
        for line in self.process.stdout:
            self.events.put((time.monotonic(), json.loads(line)))

    def send(self, **payload):
        self.process.stdin.write(json.dumps(payload) + "\n")
        self.process.stdin.flush()

    def show(self, identifier, reply=False, budget=12_000, test_notice=False):
        self.send(command="show", notice={
            "id": identifier, "title": "Chat de validação", "sender": "Remetente local",
            "body": "Notificação customizada de teste", "position": "top_center",
            "is_message": not test_notice, "test_notice": test_notice, "preview_enabled": True,
            "actions": [["reply", "Responder"]] if reply else [],
            "background": "#44468a", "input_background": "#353766", "border": "#54568f",
            "text": "#ffffff", "muted": "#ffffff",
            "reply_placeholder": "Resposta rápida", "gnome_wait_ms": budget,
        })
        return self.expect("accepted", identifier)[0]

    def expect(self, event, identifier=None, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            timestamp, data = self.events.get(timeout=max(deadline - time.monotonic(), 0.001))
            if data["event"] == "failed":
                raise AssertionError(data)
            if data["event"] == event and (identifier is None or data.get("id") == identifier):
                return timestamp, data
        raise AssertionError(f"Missing event {event} for {identifier}")

    def mapped(self):
        result = subprocess.run(
            ["xdotool", "search", "--all", "--onlyvisible", "--pid", str(self.process.pid),
             "--name", "^Superior Teams$"], capture_output=True, text=True, timeout=3,
        )
        return result.stdout.split()

    def geometry(self, window):
        output = command("xdotool", "getwindowgeometry", "--shell", window)
        return {key: int(value) for key, value in re.findall(r"^(\w+)=(\d+)$", output, re.M)}

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.reader.join(timeout=1)
        self.process.stdout.close()


class GnomeBanners(unittest.TestCase):
    def setUp(self):
        self.helper = Helper()
        self.addCleanup(self.helper.close)

    def test_single_banner_timeout_and_manual_close(self):
        helper = self.helper
        if not options.coordinated:
            self.park_pointer()
        started = helper.show("one")
        shown, _ = helper.expect("shown", "one")
        self.assertEqual(len(wait_until(helper.mapped)), 1)
        if options.reduced_motion:
            self.assertLess(shown - started, 0.18)
        else:
            self.assertGreaterEqual(shown - started, 0.20)
        finished, _ = helper.expect("finished", "one", timeout=7)
        self.assertGreaterEqual(finished - shown, 3.9)
        self.assertFalse(helper.mapped())

        for number in range(options.burst_size):
            identifier = f"consecutive-{number}"
            helper.show(identifier)
            helper.expect("shown", identifier)
            self.assertEqual(len(wait_until(helper.mapped)), 1)
            helper.send(command="close", id=identifier)
            helper.expect("finished", identifier)
            self.assertFalse(helper.mapped())

    def test_test_notice_expires_while_hovered(self):
        helper = self.helper
        self.park_pointer()
        started = helper.show("settings-test", test_notice=True)
        shown, _ = helper.expect("shown", "settings-test")
        window, = wait_until(helper.mapped)
        bounds = helper.geometry(window)
        command(
            "xdotool", "mousemove", "--window", window,
            str(bounds["WIDTH"] // 2), "80",
        )
        finished, _ = helper.expect("finished", "settings-test", timeout=7)
        self.assertGreaterEqual(finished - shown, 3.9)
        self.assertLessEqual(finished - started, 5.5)
        self.assertFalse(helper.mapped())

    def test_hover_reply_and_click_focus(self):
        helper = self.helper
        self.park_pointer()

        focus_before = command("xdotool", "getwindowfocus", "-f")
        helper.show("draft", reply=True)
        helper.expect("shown", "draft")
        self.assertEqual(command("xdotool", "getwindowfocus", "-f"), focus_before)
        window, = helper.mapped()
        bounds = helper.geometry(window)
        self.assertEqual(bounds["WIDTH"], 405)
        self.assertEqual(bounds["HEIGHT"], 230)  # 214-point card plus 16-point travel area
        x = 70
        y = bounds["HEIGHT"] - 42
        command("xdotool", "mousemove", "--window", window, str(x), str(y))
        time.sleep(4.4)
        self.assertEqual(helper.mapped(), [window], "hover must pause expiration")
        if not options.interactive_reply:
            helper.send(command="close", id="draft")
            helper.expect("finished", "draft")
            return
        command("xdotool", "click", "1")
        helper.expect("draft", "draft", timeout=2)
        command("xdotool", "type", "12345")
        command("xdotool", "mousemove", "100", "400")
        if options.coordinated:
            native = native_banner()
            self.addCleanup(close_native, native)
            wait_until(lambda: region().startswith("(true,"))
            wait_until(lambda: not helper.mapped())
            close_native(native)
            wait_until(lambda: helper.mapped() == [window])
        else:
            helper.send(command="gnome_quiet", quiet=True)
            wait_until(lambda: not helper.mapped())
            helper.send(command="gnome_quiet", quiet=False)
            wait_until(lambda: helper.mapped() == [window])
        helper.expect("resumed", "draft", timeout=3)
        command("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")
        command("xdotool", "key", "Return")
        _, action = helper.expect("action", "draft", timeout=3)
        self.assertEqual(action["reply"], "12345")
        helper.send(command="close", id="draft")
        helper.expect("finished", "draft")

    def park_pointer(self):
        pointer = command("xdotool", "getmouselocation", "--shell")
        position = dict(re.findall(r"^(X|Y)=(\d+)$", pointer, re.M))
        if len(position) == 2:
            self.addCleanup(command, "xdotool", "mousemove", position["X"], position["Y"])
        command("xdotool", "mousemove", "100", "400")
    def test_native_banner_before_custom(self):
        helper = self.helper
        native = native_banner()
        self.addCleanup(close_native, native)
        if options.coordinated:
            wait_until(lambda: region().startswith("(true,"))
        helper.show("beside-native")
        if options.coordinated:
            self.assertFalse(helper.mapped())
            close_native(native)
        helper.expect("shown", "beside-native")
        window, = helper.mapped()
        bounds = helper.geometry(window)
        if options.coordinated:
            self.assertLess(bounds["Y"], 150)
            native_during = native_banner()
            self.addCleanup(close_native, native_during)
            wait_until(lambda: region().startswith("(true,"))
            wait_until(lambda: not helper.mapped())
            close_native(native_during)
            wait_until(lambda: helper.mapped() == [window])
            helper.expect("resumed", "beside-native", timeout=3)
        else:
            _, height = map(int, command("xdotool", "getdisplaygeometry").split())
            self.assertLess(bounds["Y"], height // 2)
            native_during = native_banner()
            self.addCleanup(close_native, native_during)
            self.assertEqual(helper.geometry(window), bounds)
        helper.send(command="close", id="beside-native")
        helper.expect("finished", "beside-native")

    def test_session_policy(self):
        if not options.isolated_policy:
            self.skipTest("requires an isolated GNOME settings profile")
        helper = self.helper
        command("gsettings", "set", "org.gnome.desktop.notifications", "show-banners", "false")
        self.addCleanup(command, "gsettings", "set", "org.gnome.desktop.notifications", "show-banners", "true")
        helper.show("dnd", budget=800)
        helper.expect("finished", "dnd", timeout=2)
        self.assertFalse(helper.mapped())
        command("gsettings", "set", "org.gnome.desktop.notifications", "show-banners", "true")
        helper.show("dnd-cleared")
        helper.expect("shown", "dnd-cleared")
        helper.send(command="close", id="dnd-cleared")
        helper.expect("finished", "dnd-cleared")

        screen_saver = (
            "gdbus", "call", "--session", "--dest", "org.gnome.ScreenSaver",
            "--object-path", "/org/gnome/ScreenSaver",
            "--method", "org.gnome.ScreenSaver.SetActive",
        )
        self.addCleanup(command, *screen_saver, "false")
        command(*screen_saver, "true")
        helper.show("locked", budget=800)
        helper.expect("finished", "locked", timeout=2)
        self.assertFalse(helper.mapped())
        command(*screen_saver, "false")

    def test_fullscreen_reservation(self):
        if not options.isolated_policy or not options.coordinated:
            self.skipTest("requires an isolated GNOME compositor with the extension")
        client = subprocess.Popen(
            ["python3", "-c", """
import gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gtk
window = Gtk.Window(title='Superior Teams fullscreen validation')
window.fullscreen()
window.present()
Gtk.main()
"""],
            env={**os.environ, "GDK_BACKEND": "x11"},
        )
        try:
            wait_until(lambda: region().startswith("(false, true,"))
            self.helper.show("fullscreen", budget=850)
            self.helper.expect("finished", "fullscreen", timeout=2)
            self.assertFalse(self.helper.mapped())
        finally:
            client.terminate()
            client.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--coordinated", action="store_true")
    parser.add_argument("--reduced-motion", action="store_true")
    parser.add_argument("--isolated-policy", action="store_true")
    parser.add_argument("--interactive-reply", action="store_true")
    parser.add_argument("--burst-size", type=int, default=4)
    options, unittest_args = parser.parse_known_args()
    unittest.main(argv=[__file__, *unittest_args], verbosity=2)
