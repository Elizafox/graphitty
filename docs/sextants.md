# Unicode sextants

Sextants divide a cell into two columns and three rows. This gives a
bar chart three height steps per row of text. On an 80×36 surface,
`Scale::Stretch` samples 160×108 points.

![Concentric rings drawn with sextants in Kitty][sextants-image]

Run `cargo run --example text -- sextants` to draw these rings.
See the [terminal compatibility matrix][compatibility] for the font
and cell size used here.

## Requirements

- UTF-8 and single-column sextants from Symbols for Legacy Computing
- Single-column left, right, and full blocks (`▌`, `▐`, and `█`)
- ANSI foreground and background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

## Getting started

The three bars fill the bottom third, the bottom two thirds, and the
whole cell. Each pair of source columns belongs to one bar.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        sextants: Some(BackendCapabilities {
            colour_depth: ColourDepth::Colours16,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Sextants, &[])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 0, row: 0, columns: 3, rows: 1 };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let pixels = [
          0,   0,   0,   0, 255, 255,
          0,   0, 255, 255, 255, 255,
        255, 255, 255, 255, 255, 255,
    ];
    let layout = FrameLayout { width: 6, height: 3, stride: 6, format: PixelFormat::Gray8 };
    let frame = FrameView::new(layout, &pixels, None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(!output.is_empty());

    Ok(())
}
```

## Aspect ratio and font coverage

In an 8×16 pixel cell, each sample spans four pixels across and about
five pixels down. A circle drawn on a square sample grid will look tall
at that size. Use `Scale::Fit` with the actual cell dimensions to
preserve the image proportions as closely as the grid allows.

Vertical stripes can render correctly even when sextants are missing.
They can use `▌` and `▐` alone. The two shorter bars in the example
exercise glyphs specific to sextants.

## Confinement

Check that the three bars occupy exactly three columns. A fallback font
can leave visible seams between cells. Reserve a whole cell for each bar,
even where only the bottom third is filled.

See [Drawing with text][text] for sampling, partial updates, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[sextants-image]: images/sextants.png

## References

- [Unicode Symbols for Legacy Computing](https://www.unicode.org/charts/PDF/U1FB00.pdf)
- [Unicode Block Elements](https://www.unicode.org/charts/PDF/U2580.pdf)
