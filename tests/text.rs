//! Check text backends through the public presentation and transport APIs.
#[path = "support/ansi.rs"]
mod ansi;
#[path = "text/decoder.rs"]
mod decoder;
#[path = "support/sequence.rs"]
mod sequence;

use ansi::{Colour, decode};
use decoder::{mask, paint};
use graphitty::{
    Alignment, Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale,
    ShutdownMode, Surface, SurfaceId, SurfaceStream,
};

const MODES: [Backend; 5] = [
    Backend::Quadrants,
    Backend::Sextants,
    Backend::Octants,
    Backend::Braille,
    Backend::ColouredSpaces,
];

fn setup(
    backend: Backend,
    depth: ColourDepth,
    width: usize,
    height: usize,
) -> (SurfaceStream, SurfaceId) {
    let text = Some(BackendCapabilities {
        colour_depth: depth,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: true,
        confinement: Confinement::Strict,
    });
    let (across, down) = backend.samples_per_cell().unwrap();
    let terminal = Capabilities {
        cell_metrics: Some(CellMetrics {
            width: across,
            height: down,
        }),
        quadrants: text,
        sextants: text,
        octants: text,
        braille: text,
        coloured_spaces: text,
        ..Capabilities::default()
    };
    let mut stream = SurfaceStream::with_backend(terminal.select(backend, &[]).unwrap()).unwrap();
    let mut surface = Surface::new(
        CellRect {
            column: 2,
            row: 1,
            columns: width.div_ceil(across),
            rows: height.div_ceil(down),
        },
        Scale::Native,
    );
    surface.horizontal = Alignment::Start;
    surface.vertical = Alignment::Start;
    let id = stream.add_surface(surface).unwrap();
    (stream, id)
}

fn encode(stream: &mut SurfaceStream, id: SurfaceId, width: usize, pixels: &[u8]) -> String {
    let layout = FrameLayout {
        width,
        height: pixels.len().strict_div(width),
        stride: width,
        format: PixelFormat::Gray8,
    };
    let frame = FrameView::new(layout, pixels, None).unwrap();
    stream
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let mut bytes = Vec::new();
    stream.write_to(&mut bytes).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn monochrome_masks_use_row_order_and_braille_dot_numbering() {
    for (mode, pixels, glyph) in [
        (Backend::Quadrants, &[255, 0, 0, 255][..], '▚'),
        (Backend::Sextants, &[255, 0, 255, 0, 255, 0], '▌'),
        (Backend::Sextants, &[255, 0, 0, 0, 0, 255], '\u{1fb1f}'),
        (Backend::Octants, &[255, 0, 0, 0, 0, 0, 0, 0], '\u{1cea8}'),
        (Backend::Octants, &[255, 0, 0, 255, 0, 0, 0, 0], '\u{1cd04}'),
        (Backend::Braille, &[0, 255, 255, 0, 0, 0, 0, 255], '⢊'),
        (Backend::Braille, &[255; 8], '⣿'),
    ] {
        let (mut stream, id) = setup(mode, ColourDepth::Colours16, 2, pixels.len() / 2);
        assert_eq!(
            encode(&mut stream, id, 2, pixels),
            format!("\x1b[2;3H\x1b[0;97;40m{glyph}\x1b[0m\x1b[3G")
        );
    }
}

#[test]
fn braille_draws_dark_dots_on_a_light_surface_and_keeps_gaps_visible() {
    let (mut stream, id) = setup(Backend::Braille, ColourDepth::Colours16, 4, 4);
    let mut surface = *stream.surface(id).unwrap();
    surface.background = [255; 3];
    stream.reconfigure_surface(id, surface).unwrap();
    let mut image = [255; 16];
    image[1] = 0;
    assert_eq!(
        encode(&mut stream, id, 4, &image),
        "\x1b[2;3H\x1b[0;30;107m⠈ \x1b[0m\x1b[4G"
    );
}

#[test]
fn coloured_spaces_need_only_ascii_and_background_attributes() {
    let (mut stream, id) = setup(Backend::ColouredSpaces, ColourDepth::Colours256, 4, 1);
    assert_eq!(
        encode(&mut stream, id, 4, &[0, 255, 255, 0]),
        "\x1b[2;3H\x1b[0;48;5;16m \x1b[48;5;231m  \x1b[48;5;16m \x1b[0m\x1b[6G"
    );
}

#[test]
fn quadrants_choose_the_minimum_error_split_and_ignore_invisible_changes() {
    let (mut stream, id) = setup(Backend::Quadrants, ColourDepth::TrueColour, 2, 2);
    assert_eq!(
        encode(&mut stream, id, 2, &[0, 250, 254, 10]),
        "\x1b[2;3H\x1b[0;38;2;5;5;5;48;2;252;252;252m▚\x1b[0m\x1b[3G"
    );
    assert_eq!(encode(&mut stream, id, 2, &[1, 250, 254, 9]), "");
}

#[test]
fn unused_samples_use_the_surface_background_and_cleanup_uses_whole_cells() {
    for mode in MODES {
        let (mut stream, id) = setup(mode, ColourDepth::Colours16, 1, 1);
        let mut surface = *stream.surface(id).unwrap();
        surface.background = [0, 0, 255];
        stream.reconfigure_surface(id, surface).unwrap();
        let bytes = encode(&mut stream, id, 1, &[255]);
        if mode != Backend::ColouredSpaces {
            assert!(bytes.contains("97;104m"), "{mode:?} missing background");
        }
        surface.cells.column = 4;
        stream.reconfigure_surface(id, surface).unwrap();
        stream
            .next_presentation()
            .unwrap()
            .unwrap()
            .encode()
            .unwrap();
        let mut output = Vec::new();
        stream.write_to(&mut output).unwrap();
        assert!(output.starts_with(b"\x1b[0m\x1b[2;3H\x1b[1X\x1b[2;5H"));
        output.clear();
        stream
            .shutdown(ShutdownMode::Clear)
            .write_to(&mut output)
            .unwrap();
        assert_eq!(output, b"\x1b[0m\x1b[2;5H\x1b[1X");
    }
}

#[test]
fn partial_updates_match_full_redraws_at_every_depth() {
    for mode in MODES {
        for depth in [
            ColourDepth::Colours16,
            ColourDepth::Colours256,
            ColourDepth::TrueColour,
        ] {
            sequence::check(
                || setup(mode, depth, 64, 34),
                |bytes, screen| paint(mode, bytes, screen),
            );
        }
    }
}

#[test]
fn replacement_at_every_byte_boundary() {
    for mode in MODES {
        sequence::replacement(
            || setup(mode, ColourDepth::TrueColour, 64, 34),
            |bytes, screen| paint(mode, bytes, screen),
            72,
        );
    }
}

#[test]
fn every_two_colour_pattern_round_trips_in_one_column() {
    for mode in MODES {
        let (across, down) = mode.samples_per_cell().unwrap();
        let patterns = 1_usize << across.strict_mul(down);
        let width = patterns.strict_mul(across);
        let mut samples = Vec::new();
        for y in 0..down {
            for pattern in 0..patterns {
                for x in 0..across {
                    let bit = y.strict_mul(across).strict_add(x);
                    samples.push(if pattern & (1 << bit) == 0 { 0 } else { 255 });
                }
            }
        }
        let (mut stream, id) = setup(mode, ColourDepth::TrueColour, width, down);
        let mut surface = *stream.surface(id).unwrap();
        surface.scale = Scale::Stretch;
        stream.reconfigure_surface(id, surface).unwrap();
        let bytes = encode(&mut stream, id, width, &samples);
        let mut count = 0;
        decode(bytes.as_bytes(), |col, row, glyph, fg, bg| {
            let pattern = col.strict_sub(3);
            assert_eq!((pattern, row), (count, 2));
            let bits = mask(mode, glyph);
            for bit in 0..across.strict_mul(down) {
                let actual = if bits & (1 << bit) == 0 { bg } else { fg };
                let value = if pattern & (1 << bit) == 0 { 0 } else { 255 };
                assert_eq!(
                    actual,
                    Some(Colour::Rgb([value; 3])),
                    "{mode:?} {pattern:#x}, bit {bit}"
                );
            }
            count = count.strict_add(1);
        });
        assert_eq!(count, patterns, "{mode:?}");
    }
}

#[test]
fn stretching_rounds_damage_outwards_only_for_sampled_pixels() {
    let (mut stream, id) = setup(Backend::Quadrants, ColourDepth::Colours16, 8, 2);
    let mut surface = *stream.surface(id).unwrap();
    surface.scale = Scale::Stretch;
    stream.reconfigure_surface(id, surface).unwrap();

    // Eight samples across a sixteen-pixel source pick the odd columns.
    // The skipped column lies between the two samples of the second cell.
    let mut pixels = [0; 32];
    encode(&mut stream, id, 16, &pixels);
    pixels[6] = 255;
    assert_eq!(encode(&mut stream, id, 16, &pixels), "");
    pixels[7] = 255;
    assert_eq!(
        encode(&mut stream, id, 16, &pixels),
        "\x1b[2;4H\x1b[0;30;107m▙\x1b[0m"
    );
}
