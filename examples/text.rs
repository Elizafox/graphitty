//! Run `cargo run --example text -- braille` in a 36×12 or larger terminal.
//! Draw the same monochrome rings at each text backend's resolution.

mod common;

use graphitty::{
    CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};

fn main() -> Result<(), Box<dyn Error>> {
    let name = std::env::args().nth(1).unwrap_or_default();
    let backend = common::text_backend(
        &name,
        "choose spaces, half-blocks, quadrants, sextants, octants, or braille",
    )?;
    let mut stream = SurfaceStream::with_backend(backend)?;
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
