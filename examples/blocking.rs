//! Run with `cargo run --example blocking` in an empty 36×12 or larger terminal.
//! Draw a colour gradient from an application's existing RGB buffer.

use graphitty::{
    CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};

fn main() -> Result<(), Box<dyn Error>> {
    let mut stream = SurfaceStream::half_blocks()?;
    let cells = CellRect {
        column: 1,
        row: 1,
        columns: 32,
        rows: 8,
    };
    let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;

    let mut pixels = Vec::new();
    for green in (0..=255u8).step_by(16) {
        for red in (0..=255u8).step_by(8) {
            pixels.extend_from_slice(&[red, green, !red]);
        }
    }

    let layout = FrameLayout {
        width: 32,
        height: 16,
        stride: 32 * 3,
        format: PixelFormat::Rgb888,
    };
    let frame = FrameView::new(layout, &pixels, None)?;
    let mut output = io::stdout().lock();
    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    // The application places the prompt below the drawing and flushes stdout.
    output.write_all(b"\x1b[11;1H")?;
    output.flush()?;

    Ok(())
}
