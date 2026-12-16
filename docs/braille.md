# Braille

Braille works best with **monochrome imagery**, especially graphs and
line drawings. Each cell holds two columns of four dots. Even the full
pattern `⣿` leaves visible gaps, so use octants when you need solid fills.

![Concentric rings drawn with Braille dots in Kitty][braille-image]

Run `cargo run --example text -- braille` to draw these rings.
See the [terminal compatibility matrix][compatibility] for the font
and cell size used here.

## Requirements

- UTF-8 and single-column eight-dot Braille patterns
- ANSI foreground and background colours
- Absolute cursor positioning and a cell-aligned origin
- Text replacement mode with delayed or disabled line wrap

## Getting started

This example draws a black V on white paper. Set `surface.background` to
white so the black samples become dots. The source pixels are in ordinary
row order. graphitty handles Braille dot numbering.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
    SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        braille: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Braille, &[])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 0, row: 0, columns: 4, rows: 1 };
    let mut surface = Surface::new(cells, Scale::Stretch);
    surface.background = [255, 255, 255];
    let id = stream.add_surface(surface)?;

    let pixels = [
          0, 255, 255, 255, 255, 255, 255,   0,
        255,   0, 255, 255, 255, 255,   0, 255,
        255, 255,   0, 255, 255,   0, 255, 255,
        255, 255, 255,   0,   0, 255, 255, 255,
    ];
    let layout = FrameLayout { width: 8, height: 4, stride: 8, format: PixelFormat::Gray8 };
    let frame = FrameView::new(layout, &pixels, None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert!(str::from_utf8(&output)?.contains("⠑⢄⡠⠊"));
    Ok(())
}
```

## Choosing the background

For white lines on black, keep the default `Surface::background`. For
other combinations, choose the colour you want to see in the gaps.
This setting matters even for fully opaque input.

Of the two fitted colours, the one closer to the surface background
fills the gaps. The other paints the dots. A uniform cell uses all eight
dots over the surface background, or a space if the colours match.

Colour images are accepted. Each cell can have its own pair of colours,
so a line can switch between dots and gaps as it crosses a shaded region.

## Confinement

The spaces between dots show the cell's background colour. Drawing a
single dot replaces any text in that cell. Check that the bottom two
dots are visible and each pattern advances exactly one column.

See [Drawing with text][text] for scaling, partial updates, and cleanup.

[text]: text.md
[compatibility]: compatibility.md
[braille-image]: images/braille.png

## References

- [Unicode Braille Patterns](https://www.unicode.org/charts/PDF/U2800.pdf)
