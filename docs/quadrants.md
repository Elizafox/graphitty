# Unicode quadrants

Quadrants divide a cell into a 2×2 grid. A sprite can have twice as
much horizontal detail as it would with half-blocks. The two diagonals
`▚` and `▞` are particularly useful for sloping edges.

![Concentric rings drawn with quadrants in Kitty][quadrants-image]

Run `cargo run --example text -- quadrants` to draw these rings.
See the [terminal compatibility matrix][compatibility] for the font
and cell size used here.

## Requirements

- UTF-8 and single-column block glyphs, including `▘`, `▝`, `▖`, and `▗`
- ANSI foreground and background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

## Getting started

Four columns and two rows of pixels fit in two cells. The white samples
form a V. Both cells can use the same foreground and background colours.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        quadrants: Some(BackendCapabilities {
            colour_depth: ColourDepth::Colours256,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Quadrants, &[])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let pixels = [
        255,   0,   0, 255,
          0, 255, 255,   0,
    ];
    let layout = FrameLayout { width: 4, height: 2, stride: 4, format: PixelFormat::Gray8 };
    let frame = FrameView::new(layout, &pixels, None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(str::from_utf8(&output)?.contains("▚▞"));
    Ok(())
}
```

## Colour and detail

All 16 arrangements of two colours fit in a single glyph. For example,
two adjacent quadrants can form a horizontal or vertical half-block.
Four different colours in the same cell must share two representative
colours. Fine edges may survive this approximation better than gradients.

## Confinement

A change to one corner rewrites the entire cell. Reserve all four corners,
even if the other three are transparent. Check the diagonal characters as
well as the half-blocks before enabling strict confinement.

See [Drawing with text][text] for scaling, colour fitting, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[quadrants-image]: images/quadrants.png

## References

- [Unicode Block Elements](https://www.unicode.org/charts/PDF/U2580.pdf)
