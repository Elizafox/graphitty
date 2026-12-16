"""Launch an isolated terminal profile, and inspect graphitty's actual transfers."""

import os
import re
import subprocess
import sys
import tempfile
import time
import traceback
import tty
from pathlib import Path

import glyphs
import graphics
from visible import capture, cup, send


def command(profile, path):
    client = [sys.executable, str(Path(__file__).resolve()), profile, str(path)]
    if profile.startswith("tmux-"):
        client = [
            "tmux",
            "-f",
            "/dev/null",
            "-S",
            str(path / "tmux"),
            "new-session",
            *client,
        ]
    if profile.endswith("kitty"):
        args = [
            os.environ.get("KITTY", "kitty"),
            "--config",
            "NONE",
            "-o",
            "linux_display_server=x11",
            "-o",
            "background=#000000",
        ]
        if profile == "screen-kitty":
            args += ["-o", "term=xterm-256color", "screen", "-c", "/dev/null"]
        return [*args, *client]
    if "xterm" in profile:
        args = [
            "xterm",
            "-u8",
            "-geometry",
            "40x18",
            "-bg",
            "black",
            "-fg",
            "white",
            "-xrm",
            "*decTerminalID: vt340",
            "-xrm",
            "*privateColorRegisters: true",
        ]
        if profile == "xterm-fixed":
            args += ["-fn", "fixed"]
        return [*args, "-e", *client]
    if profile == "konsole":
        return [
            os.environ.get("KONSOLE", "konsole"),
            "--separate",
            "--hide-menubar",
            "--hide-tabbar",
            "-e",
            *client,
        ]
    if profile == "ghostty":
        return [
            "ghostty",
            "--gtk-single-instance=false",
            "--font-family=Noto Sans Mono",
            "--window-width=68",
            "--window-height=23",
            "--background=000000",
            "-e",
            *client,
        ]
    if profile.startswith("wezterm"):
        return [
            "wezterm",
            "--skip-config",
            "--config",
            "enable_wayland=false",
            "--config",
            "check_for_updates=false",
            "start",
            "--always-new-process",
            "--no-auto-connect",
            "--",
            *client,
        ]

    raise ValueError(profile)


def launch(profile):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory)
        (path / "frames").write_bytes(sys.stdin.buffer.read())
        env = dict(
            os.environ,
            GDK_BACKEND="x11",
            QT_QPA_PLATFORM="xcb",
            SCREENDIR=directory,
            SYSSCREENRC="/dev/null",
        )
        for key in ("WINDOWID", "TMUX", "STY"):
            env.pop(key, None)
        result = subprocess.run(
            command(profile, path), env=env, timeout=60, check=False
        )
        report = (path / "report").read_text()
        print(report, end="")
        result.check_returncode()
        if not report.endswith("complete\n"):
            raise RuntimeError(f"incomplete {profile} checks")


def locate(profile):
    if os.environ.get("WINDOWID"):
        return

    # Some terminals don't set WINDOWID. Run one window at a time.
    name = profile.removeprefix("tmux-").removeprefix("screen-").split("-")[0]
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        root = subprocess.check_output(
            ["xprop", "-root", "_NET_CLIENT_LIST"], text=True
        )
        for window in re.findall(r"0x[0-9a-f]+", root):
            wm = subprocess.check_output(
                ["xprop", "-id", window, "WM_CLASS"], text=True
            )
            if name in wm.lower():
                os.environ["WINDOWID"] = window
                return

    raise TimeoutError(f"no {profile} X11 window")


class Screen:
    def __init__(self, dims, log):
        self.log = log
        self.w, self.h = map(int, dims.split(b"x"))
        self.cols, self.rows = os.get_terminal_size()
        assert self.cols >= 36 and self.rows >= 14
        self.index = 4
        send(b"\033[?25l\033[2J" + cup(1, 1) + b"\033[41m \033[42m \033[41m \033[0m")
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            im = capture()
            for y in range(self.h, im.height - self.h):
                for x in range(self.w, im.width - 3 * self.w):
                    r, g, b = im.getpixel((x, y))
                    if r - g < 50 or r - b < 40:
                        continue
                    if im.getpixel((x + self.w, y))[1] < g + 40:
                        continue
                    if im.getpixel((x + 2 * self.w, y)) != (r, g, b):
                        continue
                    if im.crop((x, y, x + self.w, y + self.h)).getcolors() != [
                        (self.w * self.h, (r, g, b))
                    ]:
                        continue
                    if im.getpixel((x, y + self.h)) == (r, g, b) or im.getpixel(
                        (x, y - 1)
                    ) == (r, g, b):
                        continue
                    self.x, self.y, self.red = x - self.w, y - self.h, (r, g, b)
                    self.log(f"grid {self.cols}x{self.rows}, cells {self.w}x{self.h}")
                    return

        raise TimeoutError("grid marker missing, check GRAPHITTY_CELL")

    def shot(self, data, wait_for=None):
        # Each checkpoint uses a new marker so a stale frame can't pass.
        self.index += 1
        send(data + cup(self.index, 1) + b"\033[0;41m \033[0m")
        deadline = time.monotonic() + 5
        marked = None
        while time.monotonic() < deadline:
            im = capture().crop(
                (
                    self.x,
                    self.y,
                    self.x + self.cols * self.w,
                    self.y + self.rows * self.h,
                )
            )
            if im.getpixel((self.index * self.w + 1, self.h + 1)) == self.red:
                im.info.clear()  # Compare pixels independently of PNG metadata.
                marked = im
                if wait_for is None or wait_for(im):
                    return im

        if marked is not None:
            return marked

        raise TimeoutError(f"missing marker {self.index}")


def check(profile, path, log):
    tty.setraw(0)
    locate(profile)
    frames = (path / "frames").read_bytes().split(b"\0")
    assert frames.pop() == b""
    screen = Screen(frames[0], log)
    failures = {} if profile == "wezterm-sixel" else glyphs.check(screen, frames[1:7])

    graphics.check(profile, screen, frames[7:12], frames[12:])
    if profile == "xterm-fixed":
        assert "spaces" not in failures and {1, 2}.issubset(failures["half-blocks"][1])
    elif "xterm" in profile:
        assert failures.keys() <= {"sextants", "octants"}, failures
    else:
        assert not failures, failures


if __name__ == "__main__":
    if len(sys.argv) == 2:
        launch(sys.argv[1])
    else:
        directory = Path(sys.argv[2])
        with (directory / "report").open("w", buffering=1) as report:
            try:
                check(sys.argv[1], directory, lambda line: print(line, file=report))
            except Exception:
                traceback.print_exc(file=report)
                raise

            print("complete", file=report)
