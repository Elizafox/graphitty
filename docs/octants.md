# Unicode octants

Octants divide a cell into a 2×4 grid of solid blocks. A 160×144 image
fits in 80×36 cells at one sample per source pixel. In a cell twice as
tall as it is wide, the samples are square.

![Concentric rings drawn with octants in Kitty][octants-image]

Run `cargo run --example text -- octants` to draw these rings.
See the [terminal compatibility matrix][compatibility] for the font
and cell size used here.

## Requirements

- UTF-8 and single-column octants from Symbols for Legacy Computing Supplement
- Single-column glyphs for the older shapes in Block Elements and Symbols for Legacy Computing
- ANSI foreground and background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

## Getting started

This 4×4 diamond spans two cells. Both cells share the same two
colours, so the renderer can preserve every sample.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        octants: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Octants, &[])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let ink = [255, 184, 64];
    let sky = [12, 24, 56];
    let pixels = [
        sky, ink, ink, sky,
        ink, sky, sky, ink,
        ink, sky, sky, ink,
        sky, ink, ink, sky,
    ];
    let layout = FrameLayout { width: 4, height: 4, stride: 12, format: PixelFormat::Rgb888 };
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(!output.is_empty());
    Ok(())
}
```

## Colour and encoding cost

Eight samples still share one foreground and one background colour.
Two-colour pixel art needs no search. For a cell with three or more
colours, graphitty compares 127 ways of splitting the samples into two
groups. A photograph or a frame of random noise can therefore take
considerably longer to encode than a sprite of the same size.

For animation, use `Damage::Auto` to avoid re-encoding unchanged frames.
A change to one sample can affect the colours of all eight.

## Confinement

Reserve the whole cell even for a single lit corner. The 256 patterns
include shapes drawn with older block characters. Check a mixture of
corners, stripes, and irregular patterns for missing glyphs and changes
in column width before reporting strict confinement.

See [Drawing with text][text] for placement, colour fitting, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[octants-image]: images/octants.png

## References

- [Unicode Symbols for Legacy Computing Supplement](https://www.unicode.org/charts/PDF/U1CC00.pdf)
- [Unicode Symbols for Legacy Computing](https://www.unicode.org/charts/PDF/U1FB00.pdf)
- [Unicode Block Elements](https://www.unicode.org/charts/PDF/U2580.pdf)
