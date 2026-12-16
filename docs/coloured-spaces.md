# Coloured spaces

`Backend::ColouredSpaces` draws one sample per cell with an ASCII space
and an ANSI background colour. Use it for a coarse preview when the
terminal or its font cannot display Unicode block characters reliably.

![Concentric rings drawn with coloured spaces in Kitty][spaces-image]

Run `cargo run --example text -- spaces` to draw these rings.
See the [terminal compatibility matrix][compatibility] for the font
and cell size used here.

## Requirements

- Single-column ASCII spaces and ANSI background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

**Colour depth** depends on the terminal. The renderer supports 16 colours,
256 colours, and true colour. It needs no foreground colours or UTF-8.

## Getting started

This example draws three swatches. The transparent middle pixel takes
the surface background. The output contains only ASCII bytes, including
the escape sequences that position the cursor and set the colours.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        coloured_spaces: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::ColouredSpaces, &[])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 0, row: 0, columns: 3, rows: 1 };
    let mut surface = Surface::new(cells, Scale::Stretch);
    surface.background = [20, 32, 64];
    let id = stream.add_surface(surface)?;

    let pixels = [
        [255, 144, 32, 255],
        [0, 0, 0, 0],
        [40, 210, 235, 255],
    ];
    let layout = FrameLayout { width: 3, height: 1, stride: 12, format: PixelFormat::Rgba8888 };
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(!output.is_empty() && output.is_ascii());
    Ok(())
}
```

## Resolution and selection

An 80×36 surface can show 80×36 samples. Narrow lines can disappear
when the image is downsampled. With `Scale::Stretch`, an image with
one source pixel per cell takes on the proportions of the terminal cells.

To use spaces as a fallback, include `Backend::ColouredSpaces` at the
end of your `select_preferred` list. `select_auto` stops after half-blocks.

## Confinement

A space overwrites the previous character, even when the source pixel
is transparent. It also advances the cursor. Check the right margin for
immediate wrapping before reporting strict confinement.

See [Drawing with text][text] for placement, partial updates, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[spaces-image]: images/spaces.png

## References

- [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
