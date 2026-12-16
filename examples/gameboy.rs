//! Draw Harbour Light in an empty terminal of at least 82×40 cells.
//! See examples/gameboy/README.md for the source image and terminal settings.

mod common;

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Requirement, Scale,
    SelectedBackend, Surface, SurfaceStream,
};
use std::error::Error;
use std::io::{self, Write};

const USAGE: &str = "cargo run --example gameboy -- <backend>
Use an empty terminal of at least 82×40 cells. Kitty uses image ID 42.
Choose spaces, half-blocks, quadrants, sextants, octants, braille, kitty, or sixel.
For Kitty with the kitty-compression feature, append auto, fast, or best.
For SIXEL, add the cell size in pixels, e.g. sixel 6x13.";

const WIDTH: usize = 160;
const HEIGHT: usize = 144;
const PALETTE: [[u8; 4]; 4] = [
    [255, 243, 180, 255],
    [104, 210, 182, 255],
    [38, 102, 130, 255],
    [16, 24, 57, 255],
];

fn shades() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut decoder = png::Decoder::new(io::Cursor::new(include_bytes!("gameboy/harbour.png")));
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![[0; 4]; WIDTH * HEIGHT];
    let info = reader.next_frame(pixels.as_flattened_mut())?;
    if usize::try_from(info.width)? != WIDTH
        || usize::try_from(info.height)? != HEIGHT
        || (info.color_type, info.bit_depth) != (png::ColorType::Rgba, png::BitDepth::Eight)
    {
        return Err("expected a 160×144 colour PNG with 8-bit channels".into());
    }

    // PNG editors can reorder the palette. Keep the same light-to-dark
    // shade indices for every backend, including SIXEL colour registers.
    pixels
        .iter()
        .map(|pixel| {
            let shade = PALETTE
                .iter()
                .position(|colour| colour == pixel)
                .ok_or("unexpected colour in harbour.png")?;
            Ok(u8::try_from(shade)?)
        })
        .collect()
}

fn backend(args: &[String]) -> Result<SelectedBackend, Box<dyn Error>> {
    let graphics = BackendCapabilities {
        colour_depth: ColourDepth::TrueColour,
        placement: PlacementSupport::Cells,
        partial_updates: false,
        cleanup: false,
        confinement: Confinement::Strict,
    };
    let mut terminal = Capabilities::default();
    match args {
        [name] if name == "kitty" => {
            terminal.kitty = Some(graphics);
            Ok(terminal.select(Backend::Kitty, &[])?)
        }
        #[cfg(feature = "kitty-compression")]
        [name, mode] if name == "kitty" => {
            use graphitty::Compression;
            let compression = match mode.as_str() {
                "auto" => Compression::Auto,
                "fast" => Compression::Fast,
                "best" => Compression::Best,
                _ => return Err(USAGE.into()),
            };
            terminal.kitty = Some(graphics);
            Ok(terminal
                .select(Backend::Kitty, &[])?
                .with_kitty_compression(compression))
        }
        [name, size] if name == "sixel" => {
            let (width, height) = size.split_once('x').ok_or(USAGE)?;
            let cell = CellMetrics {
                width: width.parse()?,
                height: height.parse()?,
            };
            if cell.width > 256 || cell.height > 256 {
                return Err("cell dimensions exceed 256 pixels".into());
            }
            terminal.cell_metrics = Some(cell);
            terminal.sixel = Some(BackendCapabilities {
                colour_depth: ColourDepth::Colours16,
                confinement: Confinement::BestEffort,
                ..graphics
            });
            Ok(terminal.select(Backend::Sixel, &[Requirement::CellMetrics])?)
        }
        [name] => common::text_backend(name, USAGE),
        _ => Err(USAGE.into()),
    }
}

fn draw(selected: SelectedBackend, out: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let mut stream = if selected.backend() == Backend::Kitty {
        SurfaceStream::with_kitty_ids(selected, 42..=42)?
    } else {
        SurfaceStream::with_backend(selected)?
    };
    // At 80×36 cells, octants sample all 160×144 pixels and half-blocks
    // sample 80×72. Both use the same rectangle as the graphics protocols.
    let cells = CellRect {
        column: 1,
        row: 1,
        columns: 80,
        rows: 36,
    };
    let mut surface = Surface::new(cells, Scale::Stretch);
    surface.confinement = selected.features().confinement;
    let id = stream.add_surface(surface)?;
    let layout = FrameLayout {
        width: WIDTH,
        height: HEIGHT,
        stride: WIDTH,
        format: PixelFormat::Indexed8,
    };
    let pixels = shades()?;
    let frame = FrameView::new(layout, &pixels, Some(&PALETTE))?;
    if let Some(update) = stream.present(id, frame, Damage::Full)? {
        update.encode()?;
        stream.write_to(out)?;
    }
    out.write_all(b"\x1b[39;1H")?;
    out.flush()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [arg] if arg == "--help" || arg == "-h") {
        writeln!(io::stdout().lock(), "{USAGE}")?;
        return Ok(());
    }
    draw(backend(&args)?, &mut io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lantern_uses_all_four_shades() {
        // Scanline 29 crosses the lantern, its frame, and the night sky.
        let pixels = shades().unwrap();
        assert_eq!(pixels.len(), WIDTH * HEIGHT);
        let start = 29 * WIDTH + 104;
        assert_eq!(
            &pixels[start..start + 24],
            &[
                2, 2, 2, 3, 3, 0, 1, 1, 3, 0, 0, 0, 0, 0, 0, 0, 3, 1, 1, 0, 3, 3, 2, 2
            ]
        );
    }

    #[test]
    fn renders_with_each_backend() {
        for args in [
            "spaces",
            "half-blocks",
            "quadrants",
            "sextants",
            "octants",
            "braille",
            "kitty",
            "sixel 6x13",
        ] {
            let args: Vec<_> = args.split_whitespace().map(String::from).collect();
            let mut bytes = Vec::new();
            draw(backend(&args).unwrap(), &mut bytes).unwrap();
            assert!(bytes.windows(6).any(|w| w == b"\x1b[2;2H"));
        }
    }

    #[test]
    fn sixel_needs_a_valid_cell_size() {
        assert!(backend(&["sixel".into()]).is_err());
        for size in ["6", "0x13", "6x0", "6x9999"] {
            assert!(backend(&["sixel".into(), size.into()]).is_err());
        }
    }
}
