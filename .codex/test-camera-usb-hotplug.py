"""Deauthorize and restore the external C920 during V4L2 capture."""

import argparse
import getpass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parent.parent
LAB = ROOT / "crates/native-media-engine/target/debug/media-engine-lab"
USB_DEVICES = Path("/sys/bus/usb/devices")
EXPECTED_CAMERA = {
    "idVendor": "046d",
    "idProduct": "082d",
    "product": "HD Pro Webcam C920",
    "serial": "32EB7C0F",
}
CAMERA_NODES = [
    Path(
        "/dev/v4l/by-id/"
        f"usb-046d_HD_Pro_Webcam_C920_{EXPECTED_CAMERA['serial']}-video-index{index}"
    )
    for index in (0, 1)
]
INTEGRATED_CAMERA = Path(
    "/dev/v4l/by-id/"
    "usb-CN0F43K88LG001BRCED1A00_Integrated_Webcam_HD-video-index0"
)


def read_usb_camera():
    matches = []
    for vendor_file in USB_DEVICES.glob("*/idVendor"):
        device = vendor_file.parent
        if all(
            (device / name).is_file()
            and (device / name).read_text().strip() == value
            for name, value in EXPECTED_CAMERA.items()
        ):
            matches.append(device.resolve())
    if len(matches) != 1:
        raise RuntimeError(
            f"Expected one Logitech C920 with serial {EXPECTED_CAMERA['serial']}, "
            f"found {len(matches)}"
        )
    return matches[0]


def configure_camera_serial(serial):
    global CAMERA_NODES
    if not re.fullmatch(r"[0-9A-Fa-f]{8,32}", serial):
        raise ValueError("Camera serial must contain 8 to 32 hexadecimal characters")
    EXPECTED_CAMERA["serial"] = serial.upper()
    CAMERA_NODES = [
        Path(
            "/dev/v4l/by-id/"
            f"usb-046d_HD_Pro_Webcam_C920_{EXPECTED_CAMERA['serial']}-video-index{index}"
        )
        for index in (0, 1)
    ]


def find_camera_records():
    result = subprocess.run(
        [str(LAB), "capabilities", "--json"],
        check=True, capture_output=True, text=True,
    )
    capabilities = json.loads(result.stdout)["capabilities"]
    cameras = [
        record for record in capabilities
        if record["resource"] == "camera"
        and record["backend"] == "v4l2/pipewire"
        and record["evidence"] == "probed"
    ]
    matching = [
        record for record in cameras
        if record.get("facts", {}).get("label") == EXPECTED_CAMERA["product"]
        and os.path.realpath(record.get("facts", {}).get("path", ""))
        == str(CAMERA_NODES[0].resolve())
    ]
    if len(matching) != 1:
        raise RuntimeError(f"Expected one probed external C920, found {len(matching)}")
    return cameras, matching[0]


def v4l2_capture_open(pid, device_path):
    descriptors = Path(f"/proc/{pid}/fd")
    if not descriptors.is_dir():
        return False
    return any(
        os.path.realpath(descriptors / descriptor.name) == device_path
        for descriptor in descriptors.iterdir()
    )


def wait_until(description, predicate, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            print(description, flush=True)
            return
        time.sleep(0.1)
    raise TimeoutError(f"Timed out waiting for {description}")


def cycle_camera_authorization_once():
    if os.geteuid() != 0:
        raise RuntimeError("The camera authorization cycle must run as root")

    device = read_usb_camera()
    authorized = device / "authorized"
    if not authorized.is_file() or authorized.read_text().strip() != "1":
        raise RuntimeError(f"The C920 is not authorized at {device}")
    if not all(node.exists() for node in CAMERA_NODES):
        raise RuntimeError("Both C920 V4L2 nodes must exist before the authorization cycle")
    if not INTEGRATED_CAMERA.exists():
        raise RuntimeError("The integrated camera must remain present during the test")

    print(
        f"Verified Logitech {EXPECTED_CAMERA['product']} "
        f"{EXPECTED_CAMERA['serial']} at USB device {device.name}",
        flush=True,
    )
    authorized.write_text("0\n")
    try:
        subprocess.run(["udevadm", "settle", "--timeout=15"], check=True, timeout=17)
        wait_until("both external C920 V4L2 nodes removed", lambda: not any(
            node.exists() for node in CAMERA_NODES
        ))
        if not INTEGRATED_CAMERA.exists():
            raise RuntimeError("The integrated webcam disappeared with the C920")
    finally:
        authorized.write_text("1\n")

    subprocess.run(["udevadm", "settle", "--timeout=30"], check=True, timeout=32)
    wait_until(
        "same C920 reauthorized with both V4L2 nodes",
        lambda: all(node.exists() for node in CAMERA_NODES)
        and read_usb_camera().joinpath("idVendor").read_text().strip()
        == EXPECTED_CAMERA["idVendor"],
        timeout=90,
    )
    if not INTEGRATED_CAMERA.exists():
        raise RuntimeError("The integrated webcam is missing after C920 recovery")
    print("C920 authorization restored and both V4L2 nodes returned", flush=True)


def run_unprivileged_capture(capture_seconds):
    if not LAB.is_file():
        raise FileNotFoundError(f"Build media-engine-lab first: {LAB}")
    if not INTEGRATED_CAMERA.exists():
        raise RuntimeError("The integrated webcam must be present before this test")

    cameras, external_camera = find_camera_records()
    device_index = cameras.index(external_camera)
    device_path = external_camera["facts"]["path"]
    print(f"Starting V4L2 capture on {EXPECTED_CAMERA['product']} at {device_path}")
    with tempfile.TemporaryFile(mode="w+t") as output:
        capture = subprocess.Popen(
            [
                str(LAB), "camera-capture", "--device", str(device_index),
                "--seconds", str(capture_seconds),
            ],
            cwd=ROOT,
            stdout=output,
            stderr=subprocess.STDOUT,
        )
        try:
            wait_until(
                f"capture process opened {device_path}",
                lambda: capture.poll() is None
                and v4l2_capture_open(capture.pid, device_path),
                timeout=12,
            )
            time.sleep(2)
            password = getpass.getpass("sudo password for the C920 authorization cycle: ")
            try:
                result = subprocess.run(
                    [
                        "sudo", "-S", "-p", "",
                        sys.executable, str(Path(__file__).resolve()),
                        "--cycle-camera-authorization", "--serial",
                        EXPECTED_CAMERA["serial"],
                    ],
                    input=password + "\n",
                    text=True,
                    capture_output=True,
                )
            finally:
                del password
            sys.stdout.write(result.stdout)
            if result.stderr:
                sys.stderr.write(result.stderr)
            if result.returncode != 0:
                raise RuntimeError("The guarded C920 authorization cycle failed")
            capture_returncode = capture.wait(timeout=capture_seconds + 15)
        finally:
            if capture.poll() is None:
                capture.terminate()
                try:
                    capture.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    capture.kill()
                    capture.wait()
        output.seek(0)
        capture_log = output.read()

    print("Capture spanning the C920 authorization cycle:")
    print(capture_log.rstrip())
    print(f"Capture exit code during authorization cycle: {capture_returncode}")
    if capture_returncode != 0:
        raise RuntimeError("The V4L2 capture did not survive the C920 authorization cycle")
    live_frames = re.search(r"Frames consumed: (\d+)", capture_log)
    recovery_stats = re.search(
        r"V4L2 recovery: attempts=(\d+), successes=(\d+), failures=(\d+)",
        capture_log,
    )
    if live_frames is None or int(live_frames.group(1)) == 0:
        raise RuntimeError("The capture spanning the cycle delivered no frames")
    if recovery_stats is None or int(recovery_stats.group(2)) == 0:
        raise RuntimeError("The open capture did not report successful V4L2 recovery")

    cameras, external_camera = find_camera_records()
    device_index = cameras.index(external_camera)
    recovery = subprocess.run(
        [
            str(LAB), "camera-capture", "--device", str(device_index),
            "--seconds", "5",
        ],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    print("Fresh capture after reauthorization:")
    print(recovery.stdout.rstrip())
    frames = re.search(r"Frames consumed: (\d+)", recovery.stdout)
    if frames is None or int(frames.group(1)) == 0:
        raise RuntimeError("The reauthorized C920 produced no captured frames")
    print(f"Recovered C920 capture delivered {frames.group(1)} frames")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cycle-camera-authorization", action="store_true")
    parser.add_argument("--serial", default=EXPECTED_CAMERA["serial"])
    parser.add_argument("--capture-seconds", type=int, default=45)
    arguments = parser.parse_args()
    try:
        configure_camera_serial(arguments.serial)
    except ValueError as error:
        parser.error(str(error))
    if arguments.capture_seconds < 15:
        parser.error("--capture-seconds must be at least 15")
    if arguments.cycle_camera_authorization:
        cycle_camera_authorization_once()
        return
    run_unprivileged_capture(arguments.capture_seconds)


if __name__ == "__main__":
    main()
