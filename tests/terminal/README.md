# Terminal integration tests

On Linux, `cargo test --test terminal` runs the raw PTY test. It fills a
non-blocking slave until the kernel returns `WouldBlock`, queues a second
surface, then requests each shutdown mode in turn. Bytes read from the
master must match uninterrupted output. No graphical session is required.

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

The [Rust test](visible.rs) queues a second image, resizes and moves the
first, and requests `ShutdownMode::Clear`. It starts each operation after
accepting just one byte of the preceding transfer. The terminal grid stays
the same size throughout.

The [Python client](visible.py) replays the recorded transfers. It also
erases the second image to check that invalidating the surface restores it.
At each checkpoint, the client waits for a marker and captures its own
X11 window. It compares the result with the initial screenshot plus the
expected rectangles. The text border and a separate magenta image must
survive every update.

After cleanup the Kitty client tries to place all three images again.
Both graphitty image IDs must return `ENOENT`. The magenta image must
still be available.

Verified with xterm 411 (VT340, private colour registers) for half-blocks
and SIXEL, and Kitty 0.51.1 for Kitty graphics. The Kitty comparison allows
one level of rounding in the antialiased text border. Images and blank space
must match exactly.
