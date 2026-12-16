# graphitty

graphitty (/ɡɹəˈfiː.ti/, pronounced like _graffiti_) draws pixel buffers in a
terminal. It can send RGB or RGBA images to Kitty, encode SIXEL graphics, or
draw with coloured text. You supply a framebuffer and a writer. The
application controls the terminal, input, and frame timing.

## Draw a frame

This example draws a 2×2 red and blue checkerboard in the top-left two
cells of a UTF-8 terminal. It needs true-colour and single-column
[half-blocks](docs/half-blocks.md). Each cell holds two pixels, one above
the other.

Add graphitty to your Rust project.

```sh
cargo add graphitty@0.2
```

Put the following code in `src/main.rs`, then run `cargo run`.

```rust
use graphitty::{
    CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface, SurfaceStream,
};
use std::io::{self, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = SurfaceStream::half_blocks()?;
    let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    let pixels = [red, blue, blue, red];
    let layout = FrameLayout { width: 2, height: 2, stride: 6, format: PixelFormat::Rgb888 };
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;

    let mut output = io::stdout().lock();
    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
        writeln!(output)?; // Leave the next line for the shell prompt
        output.flush()?;
    }

    Ok(())
}
```

Each row contains two RGB pixels, so the stride is six bytes. To enlarge
the checkerboard, change `columns` to 12 and `rows` to 3. The source pixels
and layout stay the same.

## Try it

Run the examples below from the root of the graphitty repository.
The three demos in the table draw at absolute screen positions. Use an
empty terminal at least 36 columns wide and 12 rows high.

| Command                                                      | What it draws                                                         | Terminal requirements                                |
| ------------------------------------------------------------ | --------------------------------------------------------------------- | ---------------------------------------------------- |
| [`cargo run --example blocking`](examples/blocking.rs)       | A gradient from a borrowed RGB buffer                                 | UTF-8, true colour, and single-cell block characters |
| [`cargo run --example nonblocking`](examples/nonblocking.rs) | Two hearts on different backgrounds sent through a bounded channel    | Same as `blocking`                                   |
| [`cargo run --example kitty`](examples/kitty.rs)             | A checkerboard that moves across the screen and back, then disappears | Kitty with image ID 42 free                          |

[`cargo run --example auto`](examples/auto.rs) replays sample probe replies
and compares the default order with a policy that requires strict
confinement and cleanup. It uses text through tmux and Screen, limits
Screen to 16 colours, and falls back to coloured spaces when the font
lacks half-blocks.

### Check your terminal

Run [`cargo run --example diagnose`](examples/diagnose.rs) in a fresh
terminal at least 48×18 cells. Look for a greyscale ramp, a blue-to-red
gradient, and vertical bars aligned on both sides of each glyph sample.
Missing glyphs can still occupy one column.

On Unix, the example uses `stty` to read replies about graphics support,
cell size, and background colour. Leave image ID 31 free for the Kitty
query. Avoid typing while the probe reads replies for about a third of a
second. Other platforms show the samples only.

- `cargo run --example diagnose -- --samples` skips all queries.
- `cargo run --example diagnose -- --kitty` needs image ID 42 free.
- `cargo run --example diagnose -- --sixel` needs a reported cell size.

The two graphics checks require a positive probe reply. Look for a solid
red rectangle near the top left, with no colour change in the first few
rows and no gaps in the right border. For scrolling, palette isolation,
and cleanup, see the [compatibility matrix](docs/compatibility.md) or
[run the screenshot tests](tests/terminal/README.md) in an isolated session.

## One Game Boy frame, four backends

The [Game Boy example](examples/gameboy.rs) draws a [PNG](examples/gameboy/harbour.png)
from [_Harbour Light_](examples/gameboy/README.md) in **80×36 cells** using
`Scale::Stretch`. Both terminals used 8×16 pixel cells, so each screenshot
shows a 640×576 image at 4× the original size.

| Source frame (160×144) | What to look for |
| :---: | :--- |
| ![A sailboat below a lighthouse, with gulls crossing the moon](examples/gameboy/harbour.png) | Half-blocks turn the gulls into dots. Octants keep their wings. Kitty smooths the edges of the lighthouse roof. SIXEL keeps them sharp. |

| [Kitty graphics](docs/kitty.md) · Kitty 0.51.1 | [SIXEL](docs/sixel.md) · xterm 411 |
| :---: | :---: |
| ![Kitty scales the 160×144 upload with soft edges](docs/images/harbour-light/kitty.png) | ![SIXEL preserves the square edges of each source pixel](docs/images/harbour-light/sixel.png) |
| **[Half-blocks](docs/half-blocks.md) · Kitty 0.51.1 · 80×72 samples** | **[Octants](docs/octants.md) · Kitty 0.51.1 · 160×144 samples** |
| ![Half-blocks simplify the gulls and the reflections on the water](docs/images/harbour-light/half-blocks.png) | ![Octants show finer detail in the gulls and the lighthouse windows](docs/images/harbour-light/octants.png) |

Run `cargo run --example gameboy -- half-blocks` in an empty terminal at
least 82 columns wide and 40 rows high. Replace `half-blocks` with
`octants`, `kitty`, or `sixel 8x16`. For SIXEL, use your terminal's actual
cell width and height in pixels. The
[Harbour Light guide](examples/gameboy/README.md) also covers compressed
Kitty uploads.

## Drawing with text

Run [`cargo run --example text -- braille`](examples/text.rs) in an empty
truecolour terminal at least 36×12 cells. Replace `braille` with any of
the names below to compare the same 64×32 monochrome image in 32×8 cells.
These screenshots are from Kitty.

| [`spaces`](docs/coloured-spaces.md)                         | [`half-blocks`](docs/half-blocks.md)                         | [`quadrants`](docs/quadrants.md)                          |
| ----------------------------------------------------------- | ------------------------------------------------------------ | --------------------------------------------------------- |
| ![Rings drawn with coloured spaces](docs/images/spaces.png) | ![Rings drawn with half-blocks](docs/images/half-blocks.png) | ![Rings drawn with quadrants](docs/images/quadrants.png)  |
| **[`sextants`](docs/sextants.md)**                          | **[`octants`](docs/octants.md)**                             | **[`braille`](docs/braille.md)**                          |
| ![Rings drawn with sextants](docs/images/sextants.png)      | ![Rings drawn with octants](docs/images/octants.png)         | ![Rings drawn with Braille dots](docs/images/braille.png) |

## Using the library

Use one `SurfaceStream` per terminal connection. Reserve a rectangle of
cells for each image with `add_surface`. The `half_blocks()` constructor
assumes a true-colour terminal and skips probing.

For other settings, describe the terminal in `Capabilities` and pass the
selected backend to `SurfaceStream::with_backend`.
`select_auto` tries Kitty, SIXEL, and half-blocks in order, skipping backends
that cannot meet your requirements. Use `select_preferred` to change the
order or exclude a backend, or `select` to request just one.

`Damage::Auto` skips unchanged frames. Once the writer accepts the last
byte, the stream uses that frame as the reference for the next comparison.
Flush buffered output when you want the terminal to see the update.

To [remove one surface](docs/README.md#removing-one-surface), call
`stream.remove_surface(id)?` and send any cleanup commands with `write_to`.
The other surfaces remain available.

Text backends and SIXEL blend transparent pixels over black by default.
Set `surface.background = [30, 30, 46]` before registration to choose a
different RGB colour. Use `reconfigure_surface` to change it later.
Kitty preserves the original alpha channel.

To match the terminal's default background, use
`Probe::new(id).with_background_query()` when probing. If the terminal
answers the OSC 11 query, `ProbeReport::background` contains the RGB colour.
Your application decides whether to apply it to a surface.

If the writer stalls, resume with the remaining bytes. While it is blocked,
`Backpressure::KeepLatest` lets you replace a waiting frame without
interrupting the transfer in progress.

## Backend guides

[Compare the backends](docs/README.md) and check the
[terminal compatibility matrix](docs/compatibility.md) for tested fonts,
terminal modes, and known rendering problems.

- [Drawing with text](docs/text.md) compares the six text backends and
  covers scaling, colour fitting, confinement, and cleanup. The names
  above each screenshot link to the individual guides.
- [Kitty graphics](docs/kitty.md) explains how to reserve image IDs, move an
  image without uploading it again, and recover a lost placement. The
  optional [`kitty-compression` feature](docs/kitty.md#compression) in this
  checkout can reduce traffic over slow connections.
- [SIXEL](docs/sixel.md) covers cell size, colour registers, and the terminal
  settings needed for partial updates and cleanup.

Run `cargo doc --no-deps --open` to read the guides alongside the API reference.

The [terminal tests](tests/terminal/README.md) check placement and cleanup
in xterm and Kitty.

## Cost per frame

With `Damage::Auto`, all eight backends wrote **zero bytes** when we
resubmitted the same 160×144 RGB frame 300 times after the initial draw.
Moving a 16×16 sprite two pixels per frame took 135 to 447 bytes per
update on average. Scrolling a checkerboard of 8×8 squares took 3,187 to
24,143 bytes per update.

| Backend | Static CPU (µs) | Sprite CPU (µs) | Sprite bytes | Scroll bytes | Noise bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Kitty graphics | 8.98 | 21.67 | 447 | 24,143 | 92,514 |
| SIXEL | 8.56 | 1,023.51 | 307 | 3,187 | 42,484 |
| Half-blocks | 17.62 | 21.44 | 135 | 12,053 | 104,882 |
| Octants | 8.91 | 21.93 | 135 | 12,053 | 108,928 |

These are averages per submission on an Intel Core Ultra 7 155H with
output sent to `io::sink()`. Producer CPU time includes generating animated
frames, encoding, and writing. The [full results](benches/README.md#local-results)
cover all eight backends, frame rates in Kitty and xterm, and what happens
when the writer stalls.

## Requirements

Requires Rust 1.95 or later.

## Changelog

See [here](CHANGELOG.md) for more information.

## Contributing

Contributions must follow the [DCO](DCO) and be signed off.

All users must abide by [Code of Conduct](CODE_OF_CONDUCT.md).

Bug reports from automated systems are not permitted. All issues must be
verified by and authored by humans before submission. Issues that fail to
comply with this requirement will be summarily closed.
