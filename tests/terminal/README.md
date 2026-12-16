# Terminal integration tests

On Linux, `cargo test --test terminal` runs the raw PTY tests. They fill a
non-blocking slave until the kernel returns `WouldBlock` during a Kitty
upload, then queue a frame for a second surface. One test removes the first
surface and draws the second. The other exercises each shutdown mode.
Bytes read from the master must match uninterrupted output. No graphical
session is required.

## Screenshot tests

Run the ignored tests in an isolated X11 or Xwayland session with Python
3.10+, Pillow, ImageMagick 7 (`magick import`), xterm with SIXEL and the
6×13 `fixed` font, and Kitty. Set `KITTY` to the executable if necessary.

```sh
KITTY="$HOME/.local/kitty.app/bin/kitty" cargo test --test terminal -- --ignored --test-threads=1
```

Use `cargo test --test terminal visible::sixel -- --ignored` to run just the
SIXEL test. The other filters are `visible::half_blocks` and `visible::kitty`.
Keep the test windows unobscured and avoid typing into them.

To verify zlib uploads and a compressed one-cell edit in Kitty with 9×20
pixel cells, run the compatibility checks with compression enabled.

```sh
cargo test --features kitty-compression --test terminal compat::compressed_kitty -- --ignored
```

The [Rust test](visible.rs) queues a second image, resizes and moves the
first, and requests `ShutdownMode::Clear`. It triggers each of these
operations after accepting just one byte of the preceding transfer.
The terminal grid stays the same size throughout.

The [Python client](visible.py) replays the recorded transfers. It also
erases the second image to check that invalidating the surface restores it.
The stream then removes that surface and draws a replacement in the same
cells. The first image must remain visible throughout both steps.
At each checkpoint, the client waits for a marker and captures its own
X11 window. It compares the result with the initial screenshot plus the
expected rectangles. The text border and a separate magenta image must
survive every update.

After cleanup the Kitty client tries to place all three images again.
Both graphitty image IDs must return `ENOENT`. The magenta image must
still be available.

We verified half-block fills and SIXEL in xterm 411 (VT340, private colour
registers) and Kitty graphics in Kitty 0.51.1. The
[terminal compatibility matrix](../../docs/compatibility.md) records the
fonts, cell sizes, and terminal modes.

The half-block test uses solid fills, which graphitty draws with coloured
spaces. It passes even when xterm's `fixed` font lacks `▀` and `▄`. Use the
[two-cell example](../../docs/half-blocks.md#getting-started) to check
those glyphs.

The Kitty comparison allows one level of rounding in the antialiased text
border. Images and blank space must match exactly.

## Compatibility profiles

Run one profile at a time in an isolated X11 session with a window
manager, `xprop`, and the screenshot dependencies above. Use an empty
terminal configuration and a UTF-8 locale. For example, to compare two
xterm fonts and reproduce the shared-register problem, run

```sh
for profile in xterm xterm-fixed xterm-shared; do
    GRAPHITTY_TERMINAL="$profile" cargo test --test terminal compat::matrix -- --ignored --nocapture
done
```

| `GRAPHITTY_TERMINAL` | Default cell size | Graphics checks |
| --- | --- | --- |
| `xterm` (default), `xterm-fixed`, `xterm-shared` | 6×13 | SIXEL with private registers or the shared-register control |
| `kitty` | 9×20 | Kitty graphics |
| `ghostty` | 10×22 | Kitty graphics |
| `wezterm`, `wezterm-sixel` | 10×22 | Kitty graphics and SIXEL in separate windows |
| `konsole` | 8×18 | Kitty graphics, SIXEL, and local erasure with ECH |
| `tmux-kitty`, `screen-kitty` | 9×20 | Probe replies and solid fills through the multiplexer |
| `tmux-xterm` | 6×13 | Probe replies and solid fills through tmux |

Set `KITTY` or `KONSOLE` to test a particular executable. For a different
font size, set `GRAPHITTY_CELL` to the measured dimensions, e.g.
`GRAPHITTY_CELL=8x16`. The client checks the grid against coloured cells
before comparing screenshots. A missing marker usually means the cell
dimensions are wrong or the window is obscured.

The [fixture generator](compat.rs) produces all glyph masks and encodes
two images, a one-cell edit, removal, and a Kitty placement with pixel
offsets. The test checks that the edit actually used a partial update.
The [client](compat.py) runs these checks in a new terminal window.

- [Text](glyphs.py) checks the cursor position after each glyph and
  samples its pixels independently. For Braille, the eight single-dot
  glyphs establish the dot positions. The `wezterm-sixel` profile skips
  the text checks covered by `wezterm`.
- [Graphics](graphics.py) checks the first band of the image, adjacent
  text, the second image, and the effect of each edit and removal. It
  tests Kitty image IDs by trying to place the removed image and the
  untouched image again. SIXEL margin checks draw in the rightmost
  column with and without a spare row.

Read the output with `--nocapture`. A passing run can reproduce a known
limitation. For example, the shared-register control expects the second
image to recolour the first. Compare the individual results with the
[matrix](../../docs/compatibility.md) before enabling a feature.
