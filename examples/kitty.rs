//! Run `cargo run --example kitty` in an empty Kitty window of at least 36×12 cells.
//! The example reserves image ID 42 and moves a checkerboard across the screen.

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement, Damage,
    FrameLayout, FrameView, PixelFormat, PlacementSupport, Requirement, Scale, ShutdownMode,
    Surface, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};
use std::time::Duration;

fn main() -> Result<(), Box<dyn Error>> {
    let terminal = Capabilities {
        kitty: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: false,
            cleanup: true,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Kitty, &[Requirement::Cleanup])?;
    let mut stream = SurfaceStream::with_kitty_ids(backend, 42..=42)?;
    let cells = CellRect {
        column: 1,
        row: 4,
        columns: 4,
        rows: 2,
    };
    let mut surface = Surface::new(cells, Scale::Stretch);
    let id = stream.add_surface(surface)?;

    // Upload several pixels per square so filtering in the terminal
    // only softens the edges of the checkerboard.
    let layout = FrameLayout {
        width: 32,
        height: 32,
        stride: 32,
        format: PixelFormat::Indexed8,
    };
    let pixels: [u8; 32 * 32] = std::array::from_fn(|i| {
        let column = (i % 32) / 8;
        let row = (i / 32) / 8;
        u8::from(column % 2 != row % 2)
    });
    let palette = [[56, 34, 108, 255], [255, 196, 64, 255]];
    let frame = FrameView::new(layout, &pixels, Some(&palette))?;
    let mut output = io::stdout().lock();
    if let Some(update) = stream.present(id, frame, Damage::Full)? {
        update.encode()?;
        stream.write_to(&mut output)?;
        output.flush()?;
    }

    // Only the column changes, so Kitty can reuse the uploaded pixels.
    for column in (2..=30).chain((1..30).rev()) {
        std::thread::sleep(Duration::from_millis(40));
        surface.cells.column = column;
        stream.reconfigure_surface(id, surface)?;
        while let Some(update) = stream.next_presentation()? {
            update.encode()?;
            stream.write_to(&mut output)?;
        }

        output.flush()?;
    }

    stream.shutdown(ShutdownMode::Clear).write_to(&mut output)?;
    output.write_all(b"\x1b[11;1H")?;
    output.flush()?;

    Ok(())
}
