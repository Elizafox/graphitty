"""Measure distinct in-image frame numbers in a terminal's X11 window."""

import argparse
import json
import os
import re
import select
import subprocess
import sys
import tempfile
import time
import traceback
import tty
from pathlib import Path

TEXT = ["HalfBlocks", "Quadrants", "Sextants", "Octants", "Braille", "ColouredSpaces"]
XTERM = {"HalfBlocks", "Sixel"}


def launch(binary, backend, scene):
    if backend not in XTERM:
        terminal = [
            os.environ.get("KITTY", "kitty"),
            "--config",
            "NONE",
            "-o",
            "linux_display_server=x11",
            "-o",
            "sync_to_monitor=no",
        ]
        if backend in TEXT:
            terminal.extend(
                ["-o", "remember_window_size=no", "-o", "initial_window_height=38c"]
            )
        version = subprocess.check_output([terminal[0], "--version"], text=True).split(
            " created"
        )[0]
    else:
        terminal = [
            "xterm",
            # The fixed font can display the stamp while missing both half-blocks.
            "-u8",
            "-geometry",
            "90x40",
            "+sb",
            "-b",
            "0",
            "-bg",
            "black",
            "-xrm",
            "*decTerminalID: vt340",
            "-xrm",
            "*privateColorRegisters: true",
            "-e",
        ]
        version = subprocess.check_output(["xterm", "-version"], text=True).strip()
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory)
        subprocess.run(
            [
                *terminal,
                sys.executable,
                str(Path(__file__).resolve()),
                "--client",
                binary,
                backend,
                scene,
                directory,
            ],
            timeout=45,
            check=True,
        )
        if (path / "error").exists():
            raise RuntimeError((path / "error").read_text())
        print(version, (path / "result").read_text(), sep=",", flush=True)


def read_stamp(window, step, y, offset):
    from gi.repository import Gdk

    strip = Gdk.pixbuf_get_from_window(window, 0, y, 10 * step, 1)
    data = strip.get_pixels()
    stride = strip.get_n_channels()
    bits = []
    for bit in range(10):
        x = (bit * step + offset) * stride
        rgb = data[x : x + 3]
        if max(rgb) < 8:
            bits.append(0)
        elif min(rgb) > 247:
            bits.append(1)
        else:
            return None
    if not bits[0]:
        return None
    gray = sum(value << i for i, value in enumerate(bits[1:]))
    number = 0
    while gray:
        number ^= gray
        gray >>= 1
    return number


def measure(binary, backend, cell, window, scene):
    w, h = cell
    if backend == "Braille":
        # Sample the upper left dot. The centre falls in a gap.
        stamp = (w, 35 * h + h // 8, w // 4)
    elif backend in TEXT:
        stamp = (w, 35 * h + h // 2, w // 2)
    else:
        stamp = (2, 142, 1)
    args = [binary, "--terminal", backend, str(w), str(h), scene]
    with subprocess.Popen(args, stdin=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            deadline = time.monotonic() + 5
            while read_stamp(window, *stamp) != 0:
                if proc.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(
                        f"{backend} {scene} baseline missing, cell={cell}"
                    )
            start = time.monotonic()
            proc.stdin.write(b"!")
            proc.stdin.close()
            seen = set()
            samples = 0
            final = 0 if scene == "Static" else 300
            while True:
                value = read_stamp(window, *stamp)
                samples += 1
                if value is not None and 0 < value <= final:
                    seen.add(value)
                elapsed = time.monotonic() - start
                if proc.poll() is not None:
                    if proc.returncode:
                        raise RuntimeError(proc.stderr.read().decode())
                    if value == final:
                        break
                if elapsed > 30:
                    raise TimeoutError(f"{backend} {scene}: last stamp {value}")
                time.sleep(0.002)
            report = proc.stderr.read().decode().strip()
            return f"{w}x{h},{report},{len(seen)},{samples},{elapsed:.6f},{len(seen) / elapsed:.2f}"
        finally:
            if proc.poll() is None:
                proc.kill()


def run(binary, backend, scene):
    os.environ["GDK_BACKEND"] = "x11"
    import gi

    gi.require_version("Gdk", "3.0")
    gi.require_version("GdkX11", "3.0")
    from gi.repository import Gdk, GdkX11

    window = GdkX11.X11Window.foreign_new_for_display(
        Gdk.Display.get_default(), int(os.environ["WINDOWID"], 0)
    )
    tty.setraw(0)
    if backend in XTERM:
        os.write(1, b"\x1b[?1070h\x1b[?80l\x1b[?8452l")
    os.write(1, b"\x1b[?25l\x1b[2J\x1b[16t")
    data = b""
    while select.select([0], [], [], 3)[0]:
        data += os.read(0, 128)
        match = re.search(rb"\x1b\[6;(\d+);(\d+)t", data)
        if match:
            cell = int(match[2]), int(match[1])
            break
    else:
        raise TimeoutError(f"cell size missing: {data!r}")
    return measure(binary, backend, cell, window, scene)


def build():
    output = subprocess.check_output(
        ["cargo", "build", "--release", "--bench", "frames", "--message-format=json"],
        text=True,
    )
    for line in output.splitlines():
        item = json.loads(line)
        if item.get("executable") and item["target"]["name"] == "frames":
            return item["executable"]
    raise RuntimeError("cargo did not produce the frames benchmark")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--client"]:
        root = Path(sys.argv[5])
        try:
            (root / "result").write_text(run(*sys.argv[2:5]))
        except Exception:
            (root / "error").write_text(traceback.format_exc())
            raise
    else:
        protocols = ["Kitty", "Sixel", *TEXT]
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--binary", type=Path, help="use an existing release build")
        parser.add_argument("--backend", choices=protocols, action="append")
        args = parser.parse_args()
        executable = str(args.binary.resolve()) if args.binary else build()
        header = subprocess.check_output([executable, "--header"], text=True).strip()
        if not header:
            raise RuntimeError("missing CSV header, rebuild the frames benchmark")
        print(
            f"terminal,cell,{header},seen,samples,observe_seconds,observed_fps",
            flush=True,
        )
        for name in args.backend or protocols:
            # Isolate the baseline from preceding images and frame numbers.
            for workload in ["Static", "Sprite", "Scroll", "Noise"]:
                launch(executable, name, workload)
