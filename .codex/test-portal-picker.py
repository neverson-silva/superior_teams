"""Run the media engine's real KDE ScreenCast test with an exact portal selection."""

import argparse
import asyncio
from contextlib import suppress
import fcntl
import os
from pathlib import Path
import signal
import subprocess
import time

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


ROOT = Path(__file__).resolve().parent.parent
INSTALL = ROOT / "artifacts/kwin-mcp"
PORTAL_APP = "xdg-desktop-portal-kde"
PORTAL_WINDOW = "org.freedesktop.impl.portal.desktop.kde"
CARGO_TEST = (
    "cargo", "test", "--locked",
    "--manifest-path", "crates/native-media-engine/tests/Cargo.toml",
    "--test", "linux_portal_screen_capture",
    "portal_picker_connects_pipewire_and_delivers_real_screen_frames",
)


async def call(client, tool, **arguments):
    result = await client.call_tool(tool, arguments)
    if result.is_error:
        raise RuntimeError(f"{tool}: {result.content}")
    return result.structured_content


async def portal_elements(client):
    tree = await call(client, "accessibility_tree", app_name=PORTAL_APP, max_depth=10)
    return tree["elements"]


async def select_source(client, test, dialog_title, source):
    deadline = time.monotonic() + 25
    expected_window = f'- {PORTAL_WINDOW} "{dialog_title}" [active]'
    while test.returncode is None and time.monotonic() < deadline:
        active = (await call(client, "active_window"))["result"]
        if expected_window in active.splitlines():
            elements = await portal_elements(client)
            matches = [
                element["rect"] for element in elements
                if element["role"] == "button"
                and element["name"] == source
                and element["rect"]
                and {"showing", "visible", "enabled"}.issubset(element["states"])
            ]
            if len(matches) > 1:
                raise RuntimeError(f"More than one visible source matches {source!r}")
            if matches and (await call(client, "active_window"))["result"] == active:
                rect = matches[0]
                await call(
                    client, "mouse_click",
                    x=rect["x"] + rect["width"] // 2,
                    y=rect["y"] + rect["height"] // 2,
                )
                print(f"Selected {source!r} in the KDE ScreenCast portal", flush=True)
                return
        await asyncio.sleep(0.25)
    raise RuntimeError(f"The portal did not offer a unique active source named {source!r}")


async def run_test(dialog_title, source):
    server = StdioServerParameters(
        command=str(INSTALL / "venv/bin/kwin-mcp"),
        args=["--default-live-session"],
        env=dict(os.environ),
    )
    async with stdio_client(server) as (read, write), ClientSession(read, write) as client:
        await client.initialize()
        await call(client, "session_connect", enable_accessibility=True)
        try:
            if any(
                element["role"] == "frame" and element["name"] == dialog_title
                and "showing" in element["states"]
                for element in await portal_elements(client)
            ):
                raise RuntimeError("A ScreenCast picker was already open before the test")
            test = await asyncio.create_subprocess_exec(
                *CARGO_TEST, "--", "--ignored", "--exact", "--nocapture",
                cwd=ROOT, start_new_session=True,
            )
            try:
                await asyncio.wait_for(select_source(client, test, dialog_title, source), 30)
                return await asyncio.wait_for(test.wait(), 30)
            finally:
                if test.returncode is None:
                    with suppress(ProcessLookupError):
                        os.killpg(test.pid, signal.SIGTERM)
                    try:
                        await asyncio.wait_for(test.wait(), 5)
                    except TimeoutError:
                        with suppress(ProcessLookupError):
                            os.killpg(test.pid, signal.SIGKILL)
                        await test.wait()
        finally:
            await call(client, "session_stop")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, help="Exact label shown in the KDE picker")
    parser.add_argument("--dialog-title", default="Compartilhamento de tela solicitado")
    args = parser.parse_args()
    with (INSTALL / "portal-test.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        subprocess.run([*CARGO_TEST, "--no-run"], cwd=ROOT, check=True)
        return asyncio.run(run_test(args.dialog_title, args.source))


if __name__ == "__main__":
    raise SystemExit(main())
