//! Run `cargo run --example text -- braille` in a 36×12 or larger terminal.
//! Draw the same monochrome rings at each text backend's resolution.

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement, Damage,
    FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};

fn main() -> Result<(), Box<dyn Error>> {
    let mode = match std::env::args().nth(1).as_deref() {
        Some("spaces") => Backend::ColouredSpaces,
        Some("half-blocks") => Backend::HalfBlocks,
        Some("quadrants") => Backend::Quadrants,
        Some("sextants") => Backend::Sextants,
        Some("octants") => Backend::Octants,
        Some("braille") => Backend::Braille,
        _ => {
            return Err(
                "choose spaces, half-blocks, quadrants, sextants, octants, or braille".into(),
            );
        }
    };
    // Choose a mode whose glyphs occupy one column in your terminal.
    let text = Some(BackendCapabilities {
        colour_depth: ColourDepth::TrueColour,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: false,
        confinement: Confinement::Strict,
    });
    let terminal = Capabilities {
        half_blocks: text,
        quadrants: text,
        sextants: text,
        octants: text,
        braille: text,
        coloured_spaces: text,
        ..Capabilities::default()
    };
    let mut stream = SurfaceStream::with_backend(terminal.select(mode, &[])?)?;
    let cells = CellRect {
        column: 1,
        row: 1,
        columns: 32,
        rows: 8,
    };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let mut pixels = Vec::new();
    for y in 0_u32..32 {
        for x in 0_u32..64 {
            let dx = x.strict_mul(2).abs_diff(63);
            let dy = y.strict_mul(2).abs_diff(31);
            let radius = dx.pow(2).strict_add(dy.pow(2)).isqrt();
            pixels.push(if (radius / 6).is_multiple_of(2) {
                255
            } else {
                0
            });
        }
    }
    let layout = FrameLayout {
        width: 64,
        height: 32,
        stride: 64,
        format: PixelFormat::Gray8,
    };
    let frame = FrameView::new(layout, &pixels, None)?;
    let mut output = io::stdout().lock();
    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    output.write_all(b"\x1b[11;1H")?;
    output.flush()?;
    Ok(())
}
