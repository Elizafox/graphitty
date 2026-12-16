"""Compare graphics against pixel rectangles and independently test local erasure."""

import re

from glyphs import read_replies
from PIL import Image
from visible import cup, host_graphic, send

RED = (255, 0, 0)
GREEN = (0, 255, 0)
BLUE = (0, 0, 255)
CLEAR = b"\033[0m\033[2J"


def mark(x, y):
    # Keep the second cell solid. If the bar is erased, a second bar can
    # shift by a fraction of a pixel when the terminal reshapes the run.
    return cup(x, y) + b"\033[0;48;2;255;0;255m| \033[0m"


def check_images(screen, protocol, frames, profile):
    red, blue, edit, remove, *extra = frames
    w, h = screen.w, screen.h
    region = (2 * w, 3 * h, 10 * w, 7 * h)
    neighbour = (12 * w, 3 * h, 15 * w, 5 * h)
    border = (10 * w, 3 * h, 11 * w, 7 * h)
    spare = (11 * w, 3 * h, 12 * w, 7 * h)
    baseline = screen.shot(CLEAR + b"".join(mark(10, y) for y in range(3, 7)))
    image = screen.shot(red)
    # A solid fill checks the first band as well as subsequent selections.
    expected = Image.new("RGB", (8 * w, 4 * h), RED)

    assert image.crop(region) == expected, f"{protocol} initial fill"

    confined = image.crop(border) == baseline.crop(border)

    assert image.crop(spare) == baseline.crop(spare), "spare column lost"

    pair = screen.shot(blue + (b"\033[7t" if protocol == "SIXEL" else b""))

    assert pair.crop(neighbour) == Image.new("RGB", (3 * w, 2 * h), BLUE)

    isolated = pair.crop(region) == expected
    expected.paste(GREEN, (w, h, 2 * w, 2 * h))
    # The image can update asynchronously after the marker. Give the
    # placement a chance to repaint without sending any more commands.
    changed = screen.shot(edit, lambda image: image.crop(region) == expected)
    patched = changed.crop(region) == expected and changed.crop(neighbour) == pair.crop(
        neighbour
    )
    cleared = screen.shot(remove)
    cleanup = cleared.crop(region) == baseline.crop(region) and cleared.crop(
        neighbour
    ) == pair.crop(neighbour)
    screen.log(
        f"{protocol}  border {confined}, isolated colours {isolated}, "
        f"one-cell patch {patched}, visible cleanup {cleanup}"
    )
    if protocol == "Kitty":
        # The removed ID has not yet been reused. The blue placement is a
        # positive control for the exact same put command.
        replay = screen.shot(
            cup(2, 3)
            + b"\033_Ga=p,i=1,p=51,C=1,q=2\033\\"
            + cup(12, 8)
            + b"\033_Ga=p,i=2,p=52,C=1,q=2\033\\"
        )
        assert replay.crop((12 * w, 8 * h, 15 * w, 10 * h)) == pair.crop(neighbour)
        released = replay.crop(region) == baseline.crop(region)
        # Reuse ID 1 with a fresh upload and check all edges of the inset.
        before = replay.crop((2 * w, 8 * h, 5 * w, 10 * h))
        before.paste(RED, (2, 3, 2 + 2 * w, 3 + h))
        after = screen.shot(extra[0]).crop((2 * w, 8 * h, 5 * w, 10 * h))
        offset = after == before
        screen.log(f"Kitty  removed ID unavailable {released}, pixel offset {offset}")
        assert offset and confined and isolated and cleanup
        if profile != "konsole":
            assert released
        if profile in ("kitty", "ghostty"):
            assert patched
    elif profile == "xterm-shared":
        assert not isolated, "shared-register control did not recolour the first image"
    elif profile == "konsole":
        assert isolated and patched
    else:
        assert confined and isolated and patched and cleanup


def margins(screen, patch):
    # Reposition the encoder's one-cell SIXEL patch against both margins.
    w, h = screen.w, screen.h
    x, y = screen.cols - 1, screen.rows - 1
    data = patch[patch.index(b"\033P") :]
    initial = screen.shot(CLEAR + mark(0, 0))
    for row in [y - 1, y]:
        image = screen.shot(cup(x, row) + data)
        scrolled = image.crop((0, 0, w, h)) != initial.crop((0, 0, w, h))
        top = (row - int(scrolled)) * h
        assert image.crop((x * w, top, (x + 1) * w, top + h)) == Image.new(
            "RGB", (w, h), GREEN
        )
        screen.log(f"SIXEL  row {row + 1}/{y + 1} scrolled {scrolled}")
        if row < y:
            assert not scrolled


def check(profile, screen, kitty, sixel):
    if profile.startswith(("screen-", "tmux-")):
        send(b"\033_Gi=73,s=1,v=1,a=q,t=d,f=24;AAAA\033\\\033[c\033[6n")
        replies = read_replies(1)
        flags = re.search(rb"\033\[\?([0-9;]+)c", replies)
        advertised = bool(flags and b"4" in flags[1].split(b";"))
        accepted = b"\033_Gi=73;OK" in replies
        screen.log(f"multiplexer  SIXEL flag {advertised}, Kitty OK {accepted}")

        # A small fill limits the amount of text if the command leaks.
        send(CLEAR)
        w, h = screen.w, screen.h
        host_graphic("Kitty", w, h)
        im = screen.shot(b"")
        placed = im.crop((12 * w, 9 * h, 13 * w, 10 * h)) == Image.new(
            "RGB", (w, h), (255, 0, 255)
        )
        im = screen.shot(CLEAR + sixel[2])
        drawn = im.crop((3 * w, 4 * h, 4 * w, 5 * h)) == Image.new("RGB", (w, h), GREEN)
        screen.log(f"multiplexer  SIXEL fill {drawn}, Kitty fill {placed}")
        assert not placed and not accepted
        assert advertised == profile.startswith("tmux-")
        assert drawn == (profile == "tmux-xterm")

        return

    if profile in ("kitty", "konsole", "ghostty", "wezterm"):
        check_images(screen, "Kitty", kitty, profile)
    if profile in ("kitty", "ghostty", "wezterm"):
        return
    if profile.startswith("xterm"):
        send(b"\033[?80l\033[?8452l")
        send(b"\033[?1070l" if profile == "xterm-shared" else b"\033[?1070h")

    check_images(screen, "SIXEL", sixel, profile)

    if profile == "konsole":
        red, blue, _, _ = sixel
        # Reposition the second image flush against the first for ECH.
        empty = screen.shot(CLEAR)
        pair = screen.shot(red + cup(10, 3) + blue[blue.index(b"\033P") :])
        erased = screen.shot(b"".join(cup(2, y) + b"\033[8X" for y in range(3, 7)))
        w, h = screen.w, screen.h
        box = (10 * w, 3 * h, 13 * w, 5 * h)

        assert pair.crop(box) == Image.new("RGB", (3 * w, 2 * h), BLUE)

        first = (2 * w, 3 * h, 10 * w, 7 * h)
        screen.log(
            f"ECH  first image removed {empty.crop(first) == erased.crop(first)}, "
            f"neighbour preserved {pair.crop(box) == erased.crop(box)}"
        )

    if profile != "xterm-shared":
        margins(screen, sixel[2])
