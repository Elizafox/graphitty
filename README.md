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

To try it from a Rust project next to this checkout, run
`cargo add graphitty --path ../graphitty`, put the following code in
`src/main.rs`, and run `cargo run`.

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

Run these examples from the repository in an empty terminal at least
36 columns wide and 12 rows high. They draw at absolute screen positions.

| Command                                                      | What it draws                                                         | Terminal requirements                                |
| ------------------------------------------------------------ | --------------------------------------------------------------------- | ---------------------------------------------------- |
| [`cargo run --example blocking`](examples/blocking.rs)       | A gradient from a borrowed RGB buffer                                 | UTF-8, true colour, and single-cell block characters |
| [`cargo run --example nonblocking`](examples/nonblocking.rs) | Two hearts on different backgrounds sent through a bounded channel    | Same as `blocking`                                   |
| [`cargo run --example kitty`](examples/kitty.rs)             | A checkerboard that moves across the screen and back, then disappears | Kitty with image ID 42 free                          |

[`cargo run --example auto`](examples/auto.rs) replays sample probe replies
and prints which backend graphitty would choose with and without strict
confinement. You can run it in any terminal.

## Drawing with text

Run [`cargo run --example text -- braille`](examples/text.rs) in a truecolour
terminal. Replace `braille` with any of the names below to compare the same
64×32 monochrome image in 32×8 cells. These screenshots are from Kitty.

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

[Compare the backends](docs/README.md) or start with a working example for
your terminal.

- [Drawing with text](docs/text.md) compares the six text backends and
  covers scaling, colour fitting, confinement, and cleanup. The names
  above each screenshot link to the individual guides.
- [Kitty graphics](docs/kitty.md) explains how to reserve image IDs, move an
  image without uploading it again, and recover a lost placement.
- [SIXEL](docs/sixel.md) covers cell size, colour registers, and the terminal
  settings needed for partial updates and cleanup.

Run `cargo doc --no-deps --open` to read the guides alongside the API reference.

The [terminal tests](tests/terminal/README.md) check placement and cleanup
in xterm and Kitty. The [benchmarks](benches/README.md) measure encoding
time and visible frame rates separately.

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
