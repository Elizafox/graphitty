# Unicode half-blocks

Half-blocks draw an image as coloured text. Each cell holds two samples,
one above the other. An 80×24 terminal can therefore display 80×48 samples.
This works well for small sprites, previews, and terminals without a graphics
protocol.

![Concentric rings drawn with half-blocks in Kitty][half-blocks-image]

Run `cargo run --example text -- half-blocks` to draw these rings.

## Requirements

- UTF-8 and single-column glyphs for `▀`, `▄`, and `█`
- ANSI foreground and background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

`SurfaceStream::half_blocks()` assumes truecolour support and enables
partial updates and cleanup. Cleanup requires the erase-character command
(ECH). The constructor leaves the cell size unknown, so use `Scale::Stretch`
with no pixel offset. To supply cell dimensions, choose a lower colour depth,
or disable cleanup, use `Capabilities::select` with `Backend::HalfBlocks`
and pass the result to `SurfaceStream::with_backend`.

## Getting started

This example draws two cells. The top half of the first cell and the bottom
half of the second are orange. The transparent halves take the surface's
dark blue background. The program collects the output in memory.

```rust
use graphitty::{
    CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface, SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut stream = SurfaceStream::half_blocks()?;
    let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
    let mut surface = Surface::new(cells, Scale::Stretch);
    surface.background = [20, 32, 64];
    let id = stream.add_surface(surface)?;

    let orange = [255, 144, 32, 255];
    let clear = [0, 0, 0, 0];
    let pixels = [orange, clear, clear, orange];
    let layout = FrameLayout { width: 2, height: 2, stride: 8, format: PixelFormat::Rgba8888 };
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
    let mut output = Vec::new();
    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(stream.present(id, frame, Damage::Auto)?.is_none());

    Ok(())
}
```

Run `cargo run --example blocking` in an empty true-colour terminal of at
least 36×12 cells to see a gradient. The `nonblocking` example draws the
same heart on two different backgrounds.

## Colour and detail

For `▀`, the foreground paints the upper half and the background paints
the lower half. For `▄` the roles reverse. graphitty chooses the orientation
that reuses existing text colours. A solid cell can use a space with a
coloured background or a full block.

With `Scale::Stretch`, supply one source column per terminal column and
two source rows per terminal row for a one-to-one sample mapping. Each
half gets its own colour, which works well for gradients.

## Confinement

Reserve whole cells, including any unused lower halves. For example,
a 9×17 pixel image at native size in 8×16 pixel cells occupies two
columns and three half rows. The unused bottom half of each final cell
takes the surface background. A change to either half rewrites both.

See [Drawing with text][text] for scaling, palette choices, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[half-blocks-image]: images/half-blocks.png

## Terminal compatibility

The two-cell example above rendered correctly in Kitty 0.51.1 and in
xterm 411 with `xterm -u8` and the default font. With 6×13 pixel cells,
xterm gave the upper half six rows of pixels and the lower half seven.

On the same system, `xterm -u8 -fn fixed` showed missing-glyph boxes for
both half-blocks. Solid-colour cells still worked because graphitty could
draw them with spaces. To exercise both glyphs, swap the upper and lower
colours between adjacent cells as in the example.

See the [terminal compatibility matrix][compatibility] for the tested fonts
and cell sizes. For PuTTY or Windows Terminal, check the character set,
font, and colour depth before using the same settings.

- If columns drift, check the width of the block characters.
- If thin lines appear between solid cells, check glyph coverage, line
  spacing, and the font used for fallback characters.
- If colours look wrong, try the 256-colour setting and check the terminal's
  support for direct RGB text colours.

## References

- [Unicode Block Elements](https://www.unicode.org/charts/PDF/U2580.pdf)
- [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
- [PuTTY change log](https://www.chiark.greenend.org.uk/~sgtatham/putty/changes.html)
