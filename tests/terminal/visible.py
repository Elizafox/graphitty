"""Replay graphitty checkpoints in a fresh X11 terminal and inspect its window."""

import base64
import io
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

from PIL import Image, ImageChops, ImageDraw

FIRST = (3, 3, 8, 4)
SECOND = (12, 3, 4, 4)
SMALLER = (3, 3, 6, 3)
MOVED = (5, 9, 6, 3)
YELLOW = (255, 255, 0)
MARKER = b"\x1b[48;2;255;255;0m \x1b[0m"


def launch(backend):
    if backend == "Kitty":
        terminal = [
            os.environ.get("KITTY", "kitty"),
            "--config",
            "NONE",
            "-o",
            "linux_display_server=x11",
            "-o",
            "background=#000000",
        ]
    else:
        terminal = [
            "xterm",
            "-geometry",
            "40x14",
            "-fn",
            "fixed",
            "-bg",
            "black",
            "-fg",
            "white",
            "-xrm",
            "*decTerminalID: vt340",
            "-xrm",
            "*privateColorRegisters: true",
            "-e",
        ]
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory)
        (path / "frames").write_bytes(sys.stdin.buffer.read())
        subprocess.run(
            [
                *terminal,
                sys.executable,
                str(Path(__file__).resolve()),
                backend,
                directory,
            ],
            timeout=45,
            check=True,
        )
        # Terminal exit codes do not always reflect failures in the client.
        result = (path / "result").read_text()
        if result != "ok":
            raise RuntimeError(result)


def cup(x, y):
    return f"\x1b[{y + 1};{x + 1}H".encode()


def send(data):
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()


def cell_size():
    send(b"\x1b[16t")
    data = b""
    deadline = time.monotonic() + 5
    while select.select([0], [], [], max(0, deadline - time.monotonic()))[0]:
        data += os.read(0, 128)
        match = re.search(rb"\x1b\[6;(\d+);(\d+)t", data)
        if match:
            return int(match[2]), int(match[1])
    raise TimeoutError(f"no cell size in {data!r}")


def capture():
    data = subprocess.check_output(
        ["magick", "import", "-window", os.environ["WINDOWID"], "png:-"], timeout=5
    )
    return Image.open(io.BytesIO(data)).convert("RGB")


def border():
    # A closed border around each reservation, including the future destination.
    for x, y, w, h in [FIRST, SECOND, MOVED]:
        for row in [y - 1, y + h]:
            for col in range(x - 1, x + w + 1):
                yield col, row, b"#"
        for row in range(y, y + h):
            yield x - 1, row, b"|"
            yield x + w, row, b"|"


def host_graphic(backend, w, h):
    # Unrelated magenta image beside the destination. Reuse a placement
    # number (Kitty) or colour register (SIXEL) used by the stream.
    send(cup(12, 9))
    if backend == "Kitty":
        pixels = base64.b64encode(b"\xff\x00\xff" * w * h)
        send(
            f"\x1b_Ga=T,i=99,p=1,f=24,s={w},v={h},C=1,q=2;".encode()
            + pixels
            + b"\x1b\\"
        )
    else:
        # The xterm profile has 6x13 cells, two full bands and one row.
        send(b'\x1bP0;1;0q"1;1;6;13#0;2;100;0;100#0!6~-!6~-!6@\x1b\\')


def check_kitty_storage():
    # A hidden image could still be stored. Try placing it again after Clear.
    for image in (1, 2, 99):
        send(cup(12, 9) + f"\x1b_Ga=p,i={image},C=1\x1b\\".encode())
        data = b""
        deadline = time.monotonic() + 5
        while select.select([0], [], [], max(0, deadline - time.monotonic()))[0]:
            data += os.read(0, 256)
            if data.endswith(b"\x1b\\"):
                break
        prefix = f"\x1b_Gi={image};".encode()
        status = b"OK" if image == 99 else b"ENOENT"
        assert data.startswith(prefix + status) and data.endswith(b"\x1b\\"), data


def check(backend, path):
    tty.setraw(0)
    w, h = cell_size()
    cols, rows = os.get_terminal_size()
    assert cols >= 18 and rows >= 14, (cols, rows)
    if backend != "Kitty":
        assert (w, h) == (6, 13), (w, h)
        send(b"\x1b[?1070h\x1b[?80l\x1b[?8452l")
    send(b"\x1b[?25l\x1b[2J")
    send(b"".join(cup(col, row) + char for col, row, char in border()))
    host_graphic(backend, w, h)
    # A coloured space in the first cell locates the grid inside window padding.
    send(cup(0, 0) + MARKER)
    deadline = time.monotonic() + 5
    while True:
        image = capture()
        anchor = next(
            (
                (x, y)
                for y in range(image.height)
                for x in range(image.width)
                if image.getpixel((x, y)) == YELLOW
            ),
            None,
        )
        if anchor is not None:
            break
        if time.monotonic() >= deadline:
            raise TimeoutError("grid marker missing")
    x, y = anchor
    bounds = (x, y + h, x + 18 * w, y + 13 * h)
    baseline = image.crop(bounds)
    graphic = baseline.crop((12 * w, 8 * h, 13 * w, 9 * h))
    assert graphic.getcolors() == [(w * h, (255, 0, 255))], "host image missing"
    for col, row, _ in border():
        cell = baseline.crop((col * w, (row - 1) * h, (col + 1) * w, row * h))
        assert cell.getbbox(), f"sentinel missing at {col}, {row}"

    stages = [
        ("placement", FIRST, None),
        ("pair", FIRST, SECOND),
        ("resize", SMALLER, SECOND),
        ("move", MOVED, SECOND),
        ("external erase", MOVED, None),
        ("invalidation", MOVED, SECOND),
        ("surface removal", MOVED, None),
        ("surface reuse", MOVED, SECOND),
        ("clear", None, None),
    ]
    frames = (path / "frames").read_bytes().split(b"\0")
    assert frames[-1] == b""
    frames.pop()
    # Only antialiased text may round differently when Kitty adds an image
    # layer. Keep black backgrounds and the solid image pixels exact.
    tolerance = baseline.point(lambda v: int(backend == "Kitty" and 0 < v < 255))
    for index, ((label, red, green), frame) in enumerate(
        zip(stages, frames, strict=True), 1
    ):
        expected = baseline.copy()
        for rect, colour in [(red, "#ff0000"), (green, "#00ff00")]:
            if rect:
                col, row, width, height = rect
                ImageDraw.Draw(expected).rectangle(
                    (
                        col * w,
                        (row - 1) * h,
                        (col + width) * w - 1,
                        (row - 1 + height) * h - 1,
                    ),
                    fill=colour,
                )
        # Require a new visible marker before comparing. In particular the
        # clear checkpoint must not pass on a stale screenshot of the baseline.
        send(frame + cup(index, 0) + MARKER)
        deadline = time.monotonic() + 5
        while True:
            image = capture()
            marker = image.getpixel((x + index * w, y))
            actual = image.crop(bounds)
            delta = ImageChops.difference(actual, expected)
            diff = ImageChops.subtract(delta, tolerance).getbbox()
            if marker == YELLOW and not diff:
                break
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"{backend} {label}: marker {marker}, differing pixels {diff}, delta {delta.getextrema()}"
                )

    if backend == "Kitty":
        check_kitty_storage()


if __name__ == "__main__":
    if len(sys.argv) == 2:
        launch(sys.argv[1])
    else:
        root = Path(sys.argv[2])
        try:
            check(sys.argv[1], root)
        except Exception:
            (root / "result").write_text(traceback.format_exc())
            raise
        (root / "result").write_text("ok")
