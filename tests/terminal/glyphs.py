"""Check single-column advance independently of the pixels inside each cell."""

import os
import re
import select
import time

from visible import cup, send

SETS = [
    ("spaces", 1, 1),
    ("half-blocks", 1, 2),
    ("quadrants", 2, 2),
    ("sextants", 2, 3),
    ("octants", 2, 4),
    ("braille", 2, 4),
]


def read_replies(count):
    data = b""
    deadline = time.monotonic() + 3
    while len(re.findall(rb"\033\[\d+;\d+R", data)) < count:
        if not select.select([0], [], [], max(0, deadline - time.monotonic()))[0]:
            raise TimeoutError(f"expected {count} cursor reports")
        chunk = os.read(0, 4096)
        if not chunk:
            raise EOFError("terminal closed during cursor query")
        data += chunk

    return data


def cursor_reports(count):
    data = read_replies(count)
    return [(int(y), int(x)) for y, x in re.findall(rb"\033\[(\d+);(\d+)R", data)]


def dot_centres(cells, w, h):
    # Dot spacing varies by font. Locate each dot in its single-dot glyph
    # and require the eight positions to be distinct and in reading order.
    points = []
    for bit in range(8):
        cell = cells[1 << bit]
        peak = max(range(w * h), key=lambda i: cell.getpixel((i % w, i // w)))
        points.append((peak % w, peak // w))
    if any(x1 >= x2 for (x1, _), (x2, _) in zip(points[::2], points[1::2])):
        return None

    if any(a[1] >= b[1] for a, b in zip(points, points[2:])):
        return None

    return points


def check(screen, tables):
    w, h = screen.w, screen.h
    failures = {}
    for (name, nx, ny), table in zip(SETS, tables, strict=True):
        chars = table.decode()
        assert len(chars) == 1 << (nx * ny)
        send(b"\033[2J\033[0;97;40m")
        advance = []
        for start in range(0, len(chars), 32):
            row = 2 + start // 32
            line = chars[start : start + 32]
            # Absolute positioning prevents one wide glyph from hiding the next.
            for col, glyph in enumerate(line):
                colour = b"\033[107m" if name == "spaces" and col else b""
                send(cup(1 + col, row) + colour + glyph.encode() + b"\033[6n")
            reports = cursor_reports(len(line))
            for col, (y, x) in enumerate(reports):
                if (y, x) != (row + 1, col + 3):
                    advance.append(start + col)
        im = screen.shot(b"\033[0m").convert("L")
        cells = [
            im.crop(
                (
                    (1 + i % 32) * w,
                    (2 + i // 32) * h,
                    (2 + i % 32) * w,
                    (3 + i // 32) * h,
                )
            )
            for i in range(len(chars))
        ]
        points = [
            ((2 * x + 1) * w // (2 * nx), (2 * y + 1) * h // (2 * ny))
            for y in range(ny)
            for x in range(nx)
        ]
        if name == "braille":
            points = dot_centres(cells, w, h)

        wrong = [
            mask
            for mask, cell in enumerate(cells)
            if points is None
            or any(
                (cell.getpixel(point) > 127) != bool(mask & (1 << bit))
                for bit, point in enumerate(points)
            )
        ]
        screen.log(
            f"{name} ({len(chars)} masks)  advance errors {len(advance)}, "
            f"pattern errors {len(wrong)}"
        )
        if wrong or advance:
            failures[name] = (advance, wrong)

    return failures
