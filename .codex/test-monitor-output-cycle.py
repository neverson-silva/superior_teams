"""Select an external monitor, disable and restore its KDE output, then recapture it."""

import argparse
import asyncio
from contextlib import suppress
import fcntl
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import time

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


ROOT = Path(__file__).resolve().parent.parent
INSTALL = ROOT / "artifacts/kwin-mcp"
PORTAL_APP = "xdg-desktop-portal-kde"
PORTAL_WINDOW = "org.freedesktop.impl.portal.desktop.kde"
LAB = ROOT / "crates/native-media-engine/target/debug/media-engine-lab"
SCREEN_SOURCE = "Samsung Electric Company S22A33x (HDMI-A-1)"


def outputs():
    result = subprocess.run(
        ["kscreen-doctor", "-j"], check=True, capture_output=True, text=True,
    )
    return json.loads(result.stdout)["outputs"]


def monitor(connector):
    matches = [output for output in outputs() if output["name"] == connector]
    if len(matches) != 1:
        raise RuntimeError(f"Expected one KDE output named {connector!r}")
    return matches[0]


def display_snapshot():
    keys = (
        "connected", "enabled", "pos", "currentModeId", "scale",
        "rotation", "replicationSource",
    )
    return {
        output["name"]: {key: output.get(key) for key in keys}
        for output in outputs()
    }


def restore_display_snapshot(snapshot):
    current = {output["name"]: output for output in outputs()}
    rotation_names = {
        1: "none", 2: "left", 4: "inverted", 8: "right",
        16: "flipped", 32: "flipped90", 64: "flipped180",
        128: "flipped270",
    }
    arguments = []
    for name, original in snapshot.items():
        output = current.get(name)
        if output is None or not original["connected"]:
            continue
        if not original["enabled"]:
            arguments.append(f"output.{name}.disable")
            continue
        mode = next(
            (
                mode["name"] for mode in output["modes"]
                if mode["id"] == original["currentModeId"]
            ),
            None,
        )
        if mode is None:
            raise RuntimeError(f"Cannot restore the original mode for {name}")
        position = original["pos"]
        arguments.extend(
            (
                f"output.{name}.mode.{mode}",
                f"output.{name}.position.{position['x']},{position['y']}",
                f"output.{name}.scale.{original['scale']}",
                f"output.{name}.rotation.{rotation_names[original['rotation']]}",
                f"output.{name}.enable",
            )
        )
    if arguments:
        subprocess.run(["kscreen-doctor", *arguments], check=True, timeout=15)


def running_portal_video_nodes():
    result = subprocess.run(
        ["pw-dump"], check=True, capture_output=True, text=True,
    )
    dump = json.loads(result.stdout)
    return {
        node["id"] for node in dump
        if node.get("type") == "PipeWire:Interface:Node"
        and node.get("info", {}).get("state") == "running"
        and node.get("info", {}).get("props", {}).get("node.name")
        == "xdg-desktop-portal-kde"
        and node.get("info", {}).get("props", {}).get("media.class")
        == "Stream/Input/Video"
    }


async def call(client, tool, **arguments):
    result = await client.call_tool(tool, arguments)
    if result.is_error:
        raise RuntimeError(f"{tool}: {result.content}")
    return result.structured_content


async def portal_elements(client):
    tree = await call(client, "accessibility_tree", app_name=PORTAL_APP, max_depth=10)
    return tree["elements"]


async def choose_monitor(client, child, title, source):
    deadline = time.monotonic() + 25
    expected = f'- {PORTAL_WINDOW} "{title}" [active]'
    while child.returncode is None and time.monotonic() < deadline:
        active = (await call(client, "active_window"))["result"]
        if expected in active.splitlines():
            matches = [
                element["rect"] for element in await portal_elements(client)
                if element["role"] == "button"
                and element["name"] == source
                and element["rect"]
                and {"showing", "visible", "enabled"}.issubset(element["states"])
            ]
            if len(matches) > 1:
                raise RuntimeError(f"Portal offered duplicate cards named {source!r}")
            if matches and (await call(client, "active_window"))["result"] == active:
                bounds = matches[0]
                await call(
                    client, "mouse_click",
                    x=bounds["x"] + bounds["width"] // 2,
                    y=bounds["y"] + bounds["height"] // 2,
                )
                print(f"Portal source selected: {source}", flush=True)
                return
        await asyncio.sleep(0.2)
    raise RuntimeError(f"KDE did not offer the requested monitor {source!r}")


async def start_capture(client, seconds, title, source):
    before = running_portal_video_nodes()
    child = await asyncio.create_subprocess_exec(
        str(LAB), "screen-capture", "--continuous", "--seconds", str(seconds),
        cwd=ROOT, start_new_session=True,
        stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT,
    )
    lines = []

    async def read_output():
        async for line in child.stdout:
            text = line.decode(errors="replace").rstrip()
            lines.append(text)
            print(text, flush=True)

    reader = asyncio.create_task(read_output())
    try:
        await asyncio.wait_for(choose_monitor(client, child, title, source), 30)
        deadline = time.monotonic() + 20
        new_nodes = set()
        while child.returncode is None and time.monotonic() < deadline:
            new_nodes = running_portal_video_nodes() - before
            if new_nodes:
                await asyncio.sleep(1)
                print(f"Active PipeWire portal video nodes: {sorted(new_nodes)}", flush=True)
                return child, reader, lines, new_nodes
            await asyncio.sleep(0.25)
        raise RuntimeError("The selected monitor did not start a PipeWire video stream")
    except BaseException:
        if child.returncode is None:
            with suppress(ProcessLookupError):
                os.killpg(child.pid, signal.SIGTERM)
            with suppress(TimeoutError):
                await asyncio.wait_for(child.wait(), 5)
            if child.returncode is None:
                with suppress(ProcessLookupError):
                    os.killpg(child.pid, signal.SIGKILL)
                await child.wait()
        await reader
        raise


async def stop_capture(child, reader):
    if child.returncode is None:
        with suppress(ProcessLookupError):
            os.killpg(child.pid, signal.SIGTERM)
        try:
            await asyncio.wait_for(child.wait(), 5)
        except TimeoutError:
            with suppress(ProcessLookupError):
                os.killpg(child.pid, signal.SIGKILL)
            await child.wait()
    await reader
    return child.returncode


async def run_test(connector, title, source, duration, disconnect_wait):
    server = StdioServerParameters(
        command=str(INSTALL / "venv/bin/kwin-mcp"),
        args=["--default-live-session"],
        env=dict(os.environ),
    )
    async with stdio_client(server) as (read, write), ClientSession(read, write) as client:
        await client.initialize()
        await call(client, "session_connect", enable_accessibility=True)
        capture = None
        output_disabled_by_test = False
        original_layout = display_snapshot()
        try:
            try:
                original = next(
                    (item for item in outputs() if item["name"] == connector), None,
                )
                if original is None:
                    raise RuntimeError(f"KDE output {connector!r} is unavailable")
                connected = [
                    output for output in outputs()
                    if output["connected"] and output["enabled"]
                    and output["name"] != connector
                ]
                if not original["connected"] or not original["enabled"]:
                    raise RuntimeError(f"{connector} must be connected and enabled")
                if not connected:
                    raise RuntimeError(
                        "Keep another connected monitor enabled during this test"
                    )
                print(
                    f"Starting capture on {source}; preserving "
                    + ", ".join(output["name"] for output in connected),
                    flush=True,
                )
                capture = await start_capture(client, duration, title, source)

                print(f"Disabling KDE output {connector}", flush=True)
                output_disabled_by_test = True
                subprocess.run(
                    ["kscreen-doctor", f"output.{connector}.disable"],
                    check=True, timeout=10,
                )
                disconnected = monitor(connector)
                remaining = [
                    output for output in outputs()
                    if output["name"] != connector
                ]
                print(
                    f"KDE output disabled: connected={disconnected['connected']} "
                    f"enabled={disconnected['enabled']}",
                    flush=True,
                )
                if any(not output["enabled"] for output in remaining):
                    raise RuntimeError("The internal display became disabled")

                child, reader, first_log, before_nodes = capture
                try:
                    await asyncio.wait_for(child.wait(), disconnect_wait)
                    await reader
                    print(
                        f"Capture ended after output loss with exit code "
                        f"{child.returncode}",
                        flush=True,
                    )
                except TimeoutError:
                    print(
                        f"Capture stayed active for {disconnect_wait} seconds "
                        "after output loss",
                        flush=True,
                    )
                    await stop_capture(child, reader)
                active_after_loss = running_portal_video_nodes() & before_nodes
                print(
                    f"Original PipeWire video nodes still running after loss: "
                    f"{sorted(active_after_loss)}",
                    flush=True,
                )
            finally:
                if capture is not None:
                    await stop_capture(capture[0], capture[1])
                    capture = None
                if output_disabled_by_test:
                    restored = monitor(connector)
                    if restored["connected"] and not restored["enabled"]:
                        subprocess.run(
                            ["kscreen-doctor", f"output.{connector}.enable"],
                            check=True, timeout=10,
                        )
                    if display_snapshot() != original_layout:
                        restore_display_snapshot(original_layout)
                    if display_snapshot() != original_layout:
                        raise RuntimeError(
                            "KDE did not restore the original display layout"
                        )
                    print(f"Restored the original display layout for {connector}", flush=True)

            print(f"Starting a fresh capture on {source} after reconnection", flush=True)
            capture = await start_capture(client, 8, title, source)
            child, reader, lines, nodes = capture
            returncode = await asyncio.wait_for(child.wait(), 15)
            await reader
            capture = None
            if returncode != 0:
                raise RuntimeError(f"Capture after re-enabling {connector} failed")
            output = "\n".join(lines)
            frames = re.search(r"Frames consumed: (\d+)", output)
            if frames is None or int(frames.group(1)) < 1:
                raise RuntimeError(
                    f"Capture after reconnection received no frames: {output}"
                )
            print(f"Reconnected monitor delivered {frames.group(1)} frames", flush=True)
            return 0
        finally:
            if capture is not None:
                await stop_capture(capture[0], capture[1])
            await call(client, "session_stop")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--connector", default="HDMI-A-1")
    parser.add_argument("--source", default=SCREEN_SOURCE)
    parser.add_argument(
        "--dialog-title", default="Compartilhamento de tela solicitado",
    )
    parser.add_argument("--capture-seconds", type=int, default=60)
    parser.add_argument("--disconnect-wait-seconds", type=int, default=5)
    args = parser.parse_args()
    if args.capture_seconds <= args.disconnect_wait_seconds:
        parser.error("--capture-seconds must exceed --disconnect-wait-seconds")
    if not LAB.is_file():
        raise FileNotFoundError(f"Build the media-engine-lab binary first: {LAB}")
    with (INSTALL / "portal-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return asyncio.run(
            run_test(
                args.connector, args.dialog_title, args.source,
                args.capture_seconds, args.disconnect_wait_seconds,
            )
        )


if __name__ == "__main__":
    raise SystemExit(main())
