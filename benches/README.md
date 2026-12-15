# 160×144 framebuffer benchmarks

Run `cargo bench --bench frames` to measure how fast graphitty encodes frames
without waiting for a terminal. The benchmark writes to `io::sink()`, uses
6×13 pixel cells for Kitty and SIXEL, and prints CSV to stderr.

For a paced run on Linux, use Python 3 with PyGObject and GDK 3 on an X11
or Xwayland display. Install Kitty and a SIXEL-capable xterm with the
`fixed` bitmap font. The runner builds the release benchmark, opens a
fresh window for every workload and writes CSV to stdout.

```sh
KITTY="$HOME/.local/kitty.app/bin/kitty" python3 benches/observe.py
python3 benches/observe.py --backend Sixel
```

Omit `KITTY` if the executable is on PATH. Keep the windows visible at
unit scale and free of input. The observer expects a grid starting at the
window origin. Use `--backend` once per backend to select a subset.

The runner opens xterm for `Sixel` and `HalfBlocks`. It opens Kitty for
`Kitty`, `Quadrants`, `Sextants`, `Octants`, `Braille`, and `ColouredSpaces`.
Text backends need an 80×36 grid. For Braille, the observer reads the
upper left dot in each cell of the frame number. A font that places
the dot elsewhere may prevent it from reading the number.

## Workloads and counters

Each case starts with a complete RGB888 frame, which is excluded from the
measurements. Both runs then submit 300 frames, waiting for each write to
finish before submitting the next frame.

In a paced run, the observer waits for frame zero to appear before starting
the clock. The producer aims for 60 Hz and flushes stdout after each frame.
A slow writer extends the run. The producer never skips a frame to catch up.

* Static resubmits the same checkerboard with automatic damage.
* Sprite moves a 16×16 square horizontally by two pixels per tick.
* Scroll shifts an eight-pixel checkerboard by two pixels per tick.
* Noise redraws the full image from a deterministic xorshift32 sequence
  seeded separately for each frame.

Sprite and scroll use automatic damage. All workloads include a 20×4
patch at the lower left containing a white reference and a nine-bit
Gray-code frame number. The static patch stays fixed. The changing bit
adds a small damage region to animated frames, included in the counts.

Mean encode time covers `present` and `encode`, including pixel comparison
and copying the frame. Bytes, commands and drops come from the stream
counters. Peak is the largest pending transfer in bytes. Transmitted FPS
counts updates accepted by the writer per second, including the time
spent generating frames, writing output and waiting for the next tick.

The observer reads the patch from the X11 window with GDK, waiting 2 ms
between reads. It stops once the producer has exited and the final frame
number is visible. Observed FPS counts distinct nonzero frame numbers per
second over that interval. Sampling can miss brief updates or catch a frame
midway through a repaint. It measures window contents independently of
monitor refresh. A static frame should yield zero transmitted and observed
updates.

## Local results

One release run on an Intel Core Ultra 7 155H, Linux 7.3.6 x86-64, Rust
1.100.1, local raw PTYs under virtual KWin/Xwayland with software GL.

* Kitty 0.51.1 used 9×20 cells, native 160×144 RGB uploads with frame
  edits enabled and `sync_to_monitor=no`.
* xterm 411 used 6×13 cells in a 90×40 VT340 grid with private colour
  registers. SIXEL used native 160×144 rasters and 16 registers.
  Truecolour half-blocks stretched the source to 80×36 cells, sampling
  80×72 colours.

| Backend | Scene | Mean encode µs | Total bytes | Commands | Peak bytes | Drops | TX FPS | Seen | Observed FPS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Kitty | Static | 28.74 | 0 | 0 | 0 | 0 | 0.00 | 0 | 0.00 |
| Kitty | Sprite | 49.90 | 134030 | 900 | 449 | 0 | 60.00 | 300 | 59.98 |
| Kitty | Scroll | 286.78 | 7242796 | 6130 | 24285 | 0 | 60.00 | 300 | 59.97 |
| Kitty | Noise | 321.88 | 27754200 | 7500 | 92514 | 0 | 60.00 | 300 | 59.98 |
| Sixel | Static | 24.55 | 0 | 0 | 0 | 0 | 0.00 | 0 | 0.00 |
| Sixel | Sprite | 1389.23 | 88189 | 1800 | 323 | 0 | 60.00 | 300 | 59.96 |
| Sixel | Scroll | 2031.41 | 953582 | 600 | 3243 | 0 | 60.00 | 300 | 59.96 |
| Sixel | Noise | 2108.94 | 12733741 | 600 | 42817 | 0 | 60.00 | 300 | 59.97 |
| HalfBlocks | Static | 24.19 | 0 | 0 | 0 | 0 | 0.00 | 0 | 0.00 |
| HalfBlocks | Sprite | 43.96 | 40359 | 6600 | 139 | 0 | 60.00 | 300 | 59.97 |
| HalfBlocks | Scroll | 415.55 | 3615987 | 534727 | 12095 | 0 | 60.00 | 300 | 59.97 |
| HalfBlocks | Noise | 1144.97 | 31464536 | 1736678 | 105092 | 0 | 24.30 | 300 | 24.27 |

Kitty and SIXEL delivered all 300 distinct animated updates in about five
seconds per scene. The same held for half-block sprites and scrolling.
Half-block noise took 12.35 seconds to transmit, averaging 1.15 ms of
encoding per submission and about 41 ms per frame overall. Blocking on
the terminal can reduce throughput even with zero reported drops.

The unpaced run matched all twelve rows for bytes, commands, queue peaks,
transmitted counts and drops. Frame rates depend on the terminal settings
and the speed of the connection.

### Additional text backends

A separate run on the same machine used Kitty 0.51.1 with 9×20 cells,
true colour, and `sync_to_monitor=no`. Each backend stretched the same
image to 80×36 cells. The table gives mean encoding time in microseconds
and the observed frame rate for the noise workload.

| Backend | Static µs | Sprite µs | Scroll µs | Noise µs | Noise FPS |
| --- | ---: | ---: | ---: | ---: | ---: |
| ColouredSpaces | 34.73 | 48.96 | 507.14 | 572.18 | 59.97 |
| Quadrants | 28.98 | 68.79 | 619.71 | 1583.92 | 59.97 |
| Sextants | 30.50 | 47.58 | 673.61 | 3250.78 | 59.97 |
| Octants | 29.78 | 48.24 | 690.20 | 12560.91 | 59.95 |
| Braille | 33.95 | 49.92 | 708.99 | 13418.09 | 59.98 |

The observer saw all 300 updates in each animated workload. Static
frames produced no output. Noise exercises the two-colour search in
nearly every octant and Braille cell. The sprite and checkerboard use
only two colours per cell and skip that search. The half-block figures
above used a different terminal, so their frame rates also reflect the
cost of drawing text in xterm.
