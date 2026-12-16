# 160×144 framebuffer benchmarks

The [local results](#local-results) cover eight backends, four workloads,
and two backpressure policies. To repeat the measurements, run the
following commands from the repository root.

## Reproduce the runs

The first command writes frames to `io::sink()` as fast as the producer
can generate them. The second simulates a [stalled writer](#stalled-writer).
Both print CSV to stderr. The Python tests check the byte counts and
backpressure policies without opening a terminal.

```sh
cargo bench --locked --quiet --bench frames
cargo bench --locked --quiet --bench frames -- --stalled
python3 -B benches/test_frames.py
```

For a paced run on Linux, use Python 3 with PyGObject and GDK 3 on an X11
or Xwayland display. Install Kitty and a SIXEL-capable xterm with a UTF-8
font that covers both half-blocks. The [observer](observe.py) builds the
release benchmark, opens a fresh window for each case, and writes CSV to
stdout.

```sh
KITTY="$HOME/.local/kitty.app/bin/kitty" python3 benches/observe.py
python3 benches/observe.py --backend Sixel
```

Omit `KITTY` if the executable is on PATH. Keep the windows visible at
unit scale and free of input. The observer expects a grid starting at the
window origin. Use `--backend` once per backend to select a subset.

Text backends need an 80×36 grid. For Braille, the observer reads the
upper left dot in each cell of the frame number. A font that places
the dot elsewhere may prevent it from reading the number.

## Kitty compression

Compare all four [compression policies](../docs/kitty.md#compression) on
the same unpaced workloads. The test checks that each policy sends at most
as many bytes as the uncompressed run.

```sh
cargo bench --locked --quiet --features kitty-compression --bench frames -- --compression
```

`wire_ratio` divides the total bytes written by the total with compression
disabled, including Base64, headers, and placement commands. A value of
0.25 means the stream used a quarter as many bytes. Unchanged frames
produce no output, so their ratio is blank. Compare `encode_us` and
`producer_cpu_us` to see the CPU cost of saving those bytes. The benchmark
excludes terminal decompression and the initial draw.

## Throughput and paced runs

The [producer](frames.rs) draws a complete 160×144 RGB888 frame before
starting the measurements. Both runs then submit 300 frames, waiting for
each write to finish before submitting the next frame.

In a paced run, the observer waits for frame zero to appear before starting
the clock. The producer aims for 60 Hz and flushes stdout after each frame.
A slow writer extends the run. The producer never skips a frame to catch up.

* Static resubmits the same checkerboard with automatic damage.
* Sprite moves a 16×16 square horizontally by two pixels per tick.
* Scroll shifts a checkerboard of 8×8 squares by two pixels per tick.
* Noise uses `Damage::Full` to redraw the image from a deterministic
  xorshift32 sequence seeded separately for each frame.

Sprite and scroll use automatic damage. All workloads include a 20×4
patch at the lower left containing a white reference and a nine-bit
Gray-code frame number. The static patch stays fixed. The changing bit
adds a small damage region to animated frames, included in the counts.

Both CSV reports average the following measurements over all 300
submissions, including unchanged frames.

* `encode_us` measures elapsed microseconds in `present` and `encode`.
  It includes pixel comparison and copying. Frame generation and writes
  happen outside this interval.
* `bytes_per_frame` divides the bytes accepted by the writer (`bytes`) by
  the number of submissions (`frames`). Static frames cost zero bytes
  even though the producer still checks for changes.
* `producer_cpu_us` measures CPU microseconds in the Rust process. It
  includes generating animated frames, encoding, writing, flushing, and
  benchmark bookkeeping. The process clock excludes time asleep or blocked
  on output. The terminal and the Python observer run in separate processes.
  Their CPU use is outside this measurement.

`commands` and `drops` come from the stream counters. `peak_bytes` is the
largest pending transfer. Transmitted FPS (`tx_fps`) counts completed updates
per second of elapsed time, including waits for output and the next tick.

The observer reads the patch from the X11 window with GDK, waiting 2 ms
between reads. It stops once the producer has exited and the final frame
number is visible. Observed FPS counts distinct nonzero frame numbers per
second over that interval. Sampling can miss brief updates or catch a frame
midway through a repaint. It measures window contents independently of
monitor refresh. A static frame should yield zero transmitted and observed
updates.

## Stalled writer

The [stalled run](stalled/mod.rs) uses the sprite workload and a scripted
writer to compare backpressure policies on all eight backends.

After the initial draw, the writer accepts one byte of frame 1 and returns
`WouldBlock` on the next write. The producer submits frames 2 through 300
before retrying. Both policies finish frame 1 when writing resumes.

* `KeepLatest` replaces the waiting frame 298 times, then sends frame 300.
* `DropNewest` discards all 299 arrivals. Frame 1 remains the last update.

The benchmark identifies `last_frame` by matching the captured bytes
against uninterrupted renders of frame 1 alone and frame 1 followed by
frame 300. It counts the first byte in `bytes` and excludes the initial
draw from every counter. `peak_bytes` measures the largest amount of
encoded output awaiting a write. The waiting image still holds pixels
until the stream can encode it.

## Local results

We measured graphitty 0.2.0 on 15 December 2026. Each case covers one run
of 300 submissions. Timing depends on the machine, terminal, and connection.

* Intel Core Ultra 7 155H, Fedora 45, Linux 7.3.6 x86-64, and Rust 1.100.1
  with Cargo's default release settings.
* Local raw PTYs under KWin 6.8.4 on a 1280×800 virtual display with
  Xwayland 24.1.15 and software OpenGL. The observer used Python 3.15.2
  and GDK 3.24.52.
* Kitty 0.51.1 ran with `--config NONE`, `linux_display_server=x11`,
  `sync_to_monitor=no`, and 9×20 pixel cells. It displayed Kitty graphics,
  quadrants, sextants, octants, Braille, and coloured spaces.
* xterm 411 displayed SIXEL and half-blocks in a 90×40 grid of 6×13 pixel
  cells. It used VT340 mode and `-u8` with the default font. The observer
  set mode 1070 for private colour registers and reset modes 80 and 8452.
  Forcing [`-fn fixed`](../docs/compatibility.md#xterm) made the half-blocks
  unreadable even when the frame number was legible.

Kitty graphics used native RGB uploads with frame edits. SIXEL used
native 160×144 rasters and 16 colour registers. The six text backends
used true colour and stretched the image to 80×36 cells. The unpaced
and stalled runs used 6×13 pixel cells for both graphics protocols.

### Paced output in Kitty and xterm

All eight backends wrote **zero bytes** for the 300 unchanged frames.
In each animated case, the writer accepted all 300 updates and the
observer read all 300 distinct frame numbers. No frames were dropped.
The 60 Hz pacing limits these rates even when the encoder can run faster.

Bytes, elapsed encoding time, and producer CPU time are means per
submission. TX FPS counts updates accepted by the writer per second.
Observed FPS counts distinct frame numbers per second in the window
over the observer's own interval.

| Backend | Scene | Bytes/frame | Encode µs | CPU µs | TX FPS | Seen | Observed FPS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kitty graphics | Static | 0.00 | 46.31 | 57.45 | 0.00 | 0 | 0.00 |
| Kitty graphics | Sprite | 446.77 | 51.54 | 82.03 | 60.00 | 300 | 59.96 |
| Kitty graphics | Scroll | 24,142.65 | 315.54 | 376.33 | 60.00 | 300 | 59.99 |
| Kitty graphics | Noise | 92,514.00 | 318.72 | 515.38 | 60.00 | 300 | 59.98 |
| SIXEL | Static | 0.00 | 30.04 | 37.52 | 0.00 | 0 | 0.00 |
| SIXEL | Sprite | 306.69 | 1,314.41 | 1,330.55 | 60.00 | 300 | 59.97 |
| SIXEL | Scroll | 3,186.61 | 2,413.27 | 2,377.36 | 60.00 | 300 | 59.98 |
| SIXEL | Noise | 42,483.80 | 2,325.70 | 2,438.33 | 60.00 | 300 | 59.97 |
| Half-blocks | Static | 0.00 | 34.77 | 42.97 | 0.00 | 0 | 0.00 |
| Half-blocks | Sprite | 134.53 | 63.61 | 99.25 | 60.00 | 300 | 59.96 |
| Half-blocks | Scroll | 12,053.29 | 593.53 | 634.63 | 60.00 | 300 | 59.97 |
| Half-blocks | Noise | 104,881.79 | 985.98 | 1,195.80 | 60.00 | 300 | 59.97 |
| Quadrants | Static | 0.00 | 27.32 | 32.42 | 0.00 | 0 | 0.00 |
| Quadrants | Sprite | 134.53 | 54.40 | 85.56 | 60.00 | 300 | 59.97 |
| Quadrants | Scroll | 12,053.29 | 643.22 | 683.25 | 60.00 | 300 | 59.98 |
| Quadrants | Noise | 105,428.89 | 1,635.40 | 1,801.07 | 60.00 | 300 | 59.97 |
| Sextants | Static | 0.00 | 35.93 | 45.59 | 0.00 | 0 | 0.00 |
| Sextants | Sprite | 134.53 | 52.14 | 81.18 | 60.00 | 300 | 59.97 |
| Sextants | Scroll | 12,053.29 | 741.73 | 782.53 | 60.00 | 300 | 59.98 |
| Sextants | Noise | 108,669.42 | 3,322.79 | 3,454.68 | 60.00 | 300 | 59.97 |
| Octants | Static | 0.00 | 33.34 | 40.48 | 0.00 | 0 | 0.00 |
| Octants | Sprite | 134.53 | 48.89 | 80.78 | 60.00 | 300 | 59.99 |
| Octants | Scroll | 12,053.29 | 753.08 | 786.15 | 60.00 | 300 | 59.99 |
| Octants | Noise | 108,927.74 | 12,055.77 | 12,044.47 | 60.00 | 300 | 59.98 |
| Braille | Static | 0.00 | 26.95 | 33.89 | 0.00 | 0 | 0.00 |
| Braille | Sprite | 156.18 | 50.29 | 78.23 | 60.00 | 300 | 59.99 |
| Braille | Scroll | 13,482.06 | 690.06 | 725.43 | 60.00 | 300 | 59.97 |
| Braille | Noise | 106,165.25 | 11,808.77 | 11,897.44 | 60.00 | 300 | 59.96 |
| Coloured spaces | Static | 0.00 | 38.76 | 48.83 | 0.00 | 0 | 0.00 |
| Coloured spaces | Sprite | 134.53 | 64.11 | 104.10 | 60.00 | 300 | 59.97 |
| Coloured spaces | Scroll | 12,053.29 | 547.51 | 593.25 | 60.00 | 300 | 59.98 |
| Coloured spaces | Noise | 54,050.94 | 615.39 | 761.30 | 60.00 | 300 | 59.99 |

### Unpaced output

The producer wrote to `io::sink()` with no pacing. TX FPS here measures
producer throughput. The byte totals, command counts, peak queued bytes,
transmitted counts, and drops matched the paced run in all 32 cases.

For the sprite workload, SIXEL took 307 bytes per update against 447
for Kitty graphics, but used about 47 times as much producer CPU time.
For noise, octants and Braille spent nearly 12 ms per frame encoding
the image. Most cells needed a search for the best pair of colours.

| Backend | Scene | Encode µs | CPU µs | Total bytes | Commands | Peak bytes | TX FPS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kitty graphics | Static | 8.96 | 8.98 | 0 | 0 | 0 | 0.00 |
| Kitty graphics | Sprite | 14.66 | 21.67 | 134,030 | 900 | 449 | 45,820.38 |
| Kitty graphics | Scroll | 163.75 | 173.45 | 7,242,796 | 6,130 | 24,285 | 5,734.61 |
| Kitty graphics | Noise | 161.18 | 199.81 | 27,754,200 | 7,500 | 92,514 | 4,984.03 |
| SIXEL | Static | 8.56 | 8.56 | 0 | 0 | 0 | 0.00 |
| SIXEL | Sprite | 1,018.78 | 1,023.51 | 92,007 | 1,800 | 337 | 974.94 |
| SIXEL | Scroll | 2,005.76 | 2,007.71 | 955,982 | 600 | 3,251 | 496.10 |
| SIXEL | Noise | 1,914.81 | 1,945.84 | 12,745,141 | 600 | 42,855 | 511.51 |
| Half-blocks | Static | 17.63 | 17.62 | 0 | 0 | 0 | 0.00 |
| Half-blocks | Sprite | 14.48 | 21.44 | 40,359 | 6,600 | 139 | 46,496.94 |
| Half-blocks | Scroll | 336.83 | 345.47 | 3,615,987 | 534,727 | 12,095 | 2,879.85 |
| Half-blocks | Noise | 636.62 | 672.70 | 31,464,536 | 1,736,678 | 105,092 | 1,476.41 |
| Quadrants | Static | 9.12 | 9.12 | 0 | 0 | 0 | 0.00 |
| Quadrants | Sprite | 14.45 | 21.38 | 40,359 | 6,600 | 139 | 46,449.84 |
| Quadrants | Scroll | 406.24 | 414.57 | 3,615,987 | 534,727 | 12,095 | 2,397.81 |
| Quadrants | Noise | 1,250.56 | 1,285.92 | 31,628,666 | 1,736,678 | 105,585 | 774.29 |
| Sextants | Static | 9.51 | 9.49 | 0 | 0 | 0 | 0.00 |
| Sextants | Sprite | 15.18 | 22.25 | 40,359 | 6,600 | 139 | 44,732.63 |
| Sextants | Scroll | 454.59 | 463.00 | 3,615,987 | 534,727 | 12,095 | 2,150.56 |
| Sextants | Noise | 3,292.29 | 3,318.93 | 32,600,825 | 1,736,678 | 108,857 | 299.99 |
| Octants | Static | 8.95 | 8.91 | 0 | 0 | 0 | 0.00 |
| Octants | Sprite | 14.82 | 21.93 | 40,359 | 6,600 | 139 | 45,511.39 |
| Octants | Scroll | 490.08 | 498.23 | 3,615,987 | 534,727 | 12,095 | 1,998.33 |
| Octants | Noise | 11,891.47 | 11,887.57 | 32,678,323 | 1,736,678 | 109,104 | 83.78 |
| Braille | Static | 9.32 | 9.33 | 0 | 0 | 0 | 0.00 |
| Braille | Sprite | 15.11 | 22.18 | 46,854 | 6,453 | 168 | 45,005.99 |
| Braille | Scroll | 440.00 | 449.40 | 4,044,618 | 534,124 | 13,520 | 2,220.32 |
| Braille | Noise | 11,842.85 | 11,843.83 | 31,849,576 | 1,734,000 | 106,287 | 84.13 |
| Coloured spaces | Static | 9.03 | 9.03 | 0 | 0 | 0 | 0.00 |
| Coloured spaces | Sprite | 14.28 | 21.40 | 40,359 | 6,600 | 139 | 46,555.10 |
| Coloured spaces | Scroll | 307.47 | 316.16 | 3,615,987 | 534,727 | 12,095 | 3,145.58 |
| Coloured spaces | Noise | 351.99 | 389.09 | 16,215,282 | 1,736,678 | 54,192 | 2,555.04 |

<details>
<summary>Elapsed seconds and observer sample counts</summary>

The first two times cover the producer loop. The observer starts after
seeing frame zero and stops after the producer exits and the final frame
number appears. Several samples can show the same frame.

| Backend | Scene | Unpaced (s) | Paced (s) | Observer (s) | Samples |
| --- | --- | ---: | ---: | ---: | ---: |
| Kitty graphics | Static | 0.002699 | 5.000032 | 5.002006 | 2,144 |
| Kitty graphics | Sprite | 0.006547 | 5.000011 | 5.002998 | 2,084 |
| Kitty graphics | Scroll | 0.052314 | 5.000011 | 5.000572 | 2,076 |
| Kitty graphics | Noise | 0.060192 | 5.000010 | 5.001309 | 2,090 |
| SIXEL | Static | 0.002576 | 5.000019 | 5.001717 | 2,052 |
| SIXEL | Sprite | 0.307713 | 5.000006 | 5.002679 | 1,708 |
| SIXEL | Scroll | 0.604714 | 5.000010 | 5.002027 | 1,658 |
| SIXEL | Noise | 0.586498 | 5.000007 | 5.002677 | 1,686 |
| Half-blocks | Static | 0.005306 | 5.000031 | 5.002762 | 1,684 |
| Half-blocks | Sprite | 0.006452 | 5.000008 | 5.003258 | 1,643 |
| Half-blocks | Scroll | 0.104172 | 5.000006 | 5.002750 | 1,601 |
| Half-blocks | Noise | 0.203195 | 5.000024 | 5.002583 | 1,248 |
| Quadrants | Static | 0.002746 | 5.000017 | 5.001646 | 1,983 |
| Quadrants | Sprite | 0.006459 | 5.000007 | 5.002301 | 2,075 |
| Quadrants | Scroll | 0.125114 | 5.000007 | 5.001895 | 2,004 |
| Quadrants | Noise | 0.387452 | 5.000005 | 5.002679 | 1,970 |
| Sextants | Static | 0.002863 | 5.000027 | 5.002934 | 1,946 |
| Sextants | Sprite | 0.006707 | 5.000020 | 5.002295 | 1,968 |
| Sextants | Scroll | 0.139498 | 5.000009 | 5.001806 | 1,930 |
| Sextants | Noise | 1.000045 | 5.000006 | 5.002787 | 1,909 |
| Octants | Static | 0.002696 | 5.000010 | 5.002818 | 1,979 |
| Octants | Sprite | 0.006592 | 5.000013 | 5.000969 | 1,987 |
| Octants | Scroll | 0.150125 | 5.000009 | 5.000533 | 1,947 |
| Octants | Noise | 3.580674 | 5.000004 | 5.001600 | 1,914 |
| Braille | Static | 0.002806 | 5.000008 | 5.000969 | 1,989 |
| Braille | Sprite | 0.006666 | 5.000013 | 5.000917 | 1,928 |
| Braille | Scroll | 0.135116 | 5.000014 | 5.002655 | 1,949 |
| Braille | Noise | 3.565975 | 5.000011 | 5.003004 | 1,924 |
| Coloured spaces | Static | 0.002719 | 5.000031 | 5.001475 | 1,989 |
| Coloured spaces | Sprite | 0.006444 | 5.000016 | 5.002221 | 1,926 |
| Coloured spaces | Scroll | 0.095372 | 5.000009 | 5.001651 | 1,960 |
| Coloured spaces | Noise | 0.117415 | 5.000008 | 5.000539 | 1,954 |

</details>

### Output after a stall

With the [scripted stall](#stalled-writer), `KeepLatest` delivered frames
1 and 300 and dropped 298. `DropNewest` delivered frame 1 and dropped
299. These counts held for every backend. The totals and peaks below
are in bytes.

| Backend | KeepLatest bytes | KeepLatest peak | DropNewest bytes | DropNewest peak |
| --- | ---: | ---: | ---: | ---: |
| Kitty graphics | 2,987 | 2,539 | 448 | 448 |
| SIXEL | 623 | 330 | 330 | 330 |
| Half-blocks | 365 | 227 | 138 | 138 |
| Quadrants | 365 | 227 | 138 | 138 |
| Sextants | 365 | 227 | 138 | 138 |
| Octants | 365 | 227 | 138 | 138 |
| Braille | 532 | 365 | 167 | 167 |
| Coloured spaces | 365 | 227 | 138 | 138 |
