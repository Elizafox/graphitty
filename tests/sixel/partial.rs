//! Decode each cursor-positioned raster into a persistent pixel map.
use graphitty::{
    Alignment, Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, FrameLayout, FrameView, Limits, PixelFormat, PixelRect, PlacementSupport,
    Scale, Surface, SurfaceId, SurfaceStream,
};
#[path = "decoder.rs"]
mod decoder;
#[path = "../support/sequence.rs"]
mod sequence;
use decoder::{Image, paint};
const CELL: CellMetrics = CellMetrics {
    width: 4,
    height: 7,
};

fn setup(partial_updates: bool, scale: Scale) -> (SurfaceStream, SurfaceId) {
    configured(partial_updates, scale, ColourDepth::Colours16, CELL)
}

fn configured(
    partial_updates: bool,
    scale: Scale,
    depth: ColourDepth,
    cell: CellMetrics,
) -> (SurfaceStream, SurfaceId) {
    let reports = Capabilities {
        cell_metrics: Some(cell),
        sixel: Some(BackendCapabilities {
            colour_depth: depth,
            placement: PlacementSupport::Cells,
            partial_updates,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let mut stream =
        SurfaceStream::with_backend(reports.select(Backend::Sixel, &[]).unwrap()).unwrap();
    let mut surface = Surface::new(
        CellRect {
            column: 2,
            row: 1,
            columns: 16,
            rows: 5,
        },
        scale,
    );
    surface.horizontal = Alignment::Start;
    surface.vertical = Alignment::Start;
    let id = stream.add_surface(surface).unwrap();
    (stream, id)
}

fn gray(width: usize, pixels: &[u8]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width,
            height: pixels.len().strict_div(width),
            stride: width,
            format: PixelFormat::Gray8,
        },
        pixels,
        None,
    )
    .unwrap()
}

fn send(
    stream: &mut SurfaceStream,
    id: SurfaceId,
    frame: FrameView<'_>,
    damage: Damage<'_>,
    screen: &mut Image,
) -> Vec<PixelRect> {
    stream
        .present(id, frame, damage)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let areas = paint(stream.pending_bytes(), screen);
    stream.advance(stream.pending_bytes().len()).unwrap();
    areas
}

fn reference(frame: FrameView<'_>, scale: Scale) -> Image {
    let (mut stream, id) = setup(false, scale);
    let mut image = Image::new();
    send(&mut stream, id, frame, Damage::Full, &mut image);
    image
}

#[test]
fn bottom_right_cell_clips_at_every_band_and_cell_remainder() {
    for height in 1_usize..=35 {
        let (mut stream, id) = setup(true, Scale::Native);
        let mut screen = Image::new();
        let mut pixels = vec![0; height.strict_mul(61)];
        send(
            &mut stream,
            id,
            gray(61, &pixels),
            Damage::Full,
            &mut screen,
        );
        *pixels.last_mut().unwrap() = 255;
        let image = gray(61, &pixels);
        let areas = send(&mut stream, id, image, Damage::Auto, &mut screen);
        let y = height.strict_sub(1).strict_div(7).strict_mul(7);
        assert_eq!(
            areas,
            [PixelRect {
                x: 60,
                y,
                width: 1,
                height: height.strict_sub(y)
            }]
        );
        assert_eq!(screen, reference(image, Scale::Native));
        assert_eq!(stream.statistics().partial_updates, 1);
    }
}

#[test]
fn scaled_explicit_regions_use_global_samples_and_independent_palettes() {
    let (mut stream, id) = setup(true, Scale::Stretch);
    let mut screen = Image::new();
    let mut pixels: Vec<_> = (0..31 * 17)
        .map(|i| if i % 2 == 0 { 30 } else { 200 })
        .collect();
    send(
        &mut stream,
        id,
        gray(31, &pixels),
        Damage::Full,
        &mut screen,
    );
    let mut patch = vec![99; pixels.len()];
    let mut changes = Vec::new();
    for (x, y) in [(2_usize, 2_usize), (3, 2), (29, 15)] {
        let i = y.strict_mul(31).strict_add(x);
        *pixels.get_mut(i).unwrap() = 100;
        *patch.get_mut(i).unwrap() = 100;
        changes.push(PixelRect {
            x,
            y,
            width: 1,
            height: 1,
        });
    }
    let areas = send(
        &mut stream,
        id,
        gray(31, &patch),
        Damage::Rectangles(&changes),
        &mut screen,
    );
    assert_eq!(areas.len(), 2);
    assert_eq!(stream.statistics().commands, 6);
    assert_eq!(screen, reference(gray(31, &pixels), Scale::Stretch));
}

#[test]
fn background_affects_palette_selection_and_partial_updates() {
    let (mut stream, id) = setup(true, Scale::Native);
    let mut surface = *stream.surface(id).unwrap();
    surface.background = [0, 0, 255];
    stream.reconfigure_surface(id, surface).unwrap();
    let mut screen = Image::new();
    let layout = FrameLayout {
        width: 64,
        height: 1,
        stride: 64 * 4,
        format: PixelFormat::Rgba8888,
    };
    // The transparent pixel shares a register with blue, leaving room for
    // exactly fifteen shades of red. Over black this would need 17 colours.
    let mut pixels: Vec<_> = (1..=15)
        .map(|r| [r, 0, 0, 255])
        .chain([[0, 0, 255, 255]])
        .cycle()
        .take(64)
        .collect();
    let mut draw = |pixels: &[[u8; 4]], screen: &mut Image| {
        let image = FrameView::new(layout, pixels.as_flattened(), None).unwrap();
        send(&mut stream, id, image, Damage::Auto, screen)
    };
    *pixels.first_mut().unwrap() = [0; 4];
    draw(&pixels, &mut screen);
    assert_eq!(screen.get(&(0, 0)), Some(&[0, 0, 100]));
    assert_eq!(screen.get(&(14, 0)), Some(&[6, 0, 0]));

    *pixels.first_mut().unwrap() = [1, 0, 0, 255];
    let areas = draw(&pixels, &mut screen);
    assert_eq!(areas.first().unwrap().width, CELL.width);

    // Blending translucent red over blue now adds a seventeenth colour.
    *pixels.first_mut().unwrap() = [255, 0, 0, 128];
    let areas = draw(&pixels, &mut screen);
    assert_eq!(areas.first().unwrap().width, layout.width);
    assert_eq!(screen.get(&(0, 0)), Some(&[50, 0, 50]));
    assert_eq!(screen.get(&(14, 0)), Some(&[0; 3]));
}

#[test]
fn changing_quantization_mode_repaints_unchanged_pixels_in_both_directions() {
    let (mut stream, id) = setup(true, Scale::Native);
    let mut screen = Image::new();
    let mut pixels: Vec<_> = (1..=16).cycle().take(64 * 21).collect();
    send(
        &mut stream,
        id,
        gray(64, &pixels),
        Damage::Full,
        &mut screen,
    );
    for value in [170, 1] {
        *pixels.first_mut().unwrap() = value;
        let image = gray(64, &pixels);
        let areas = send(&mut stream, id, image, Damage::Auto, &mut screen);
        assert_eq!(
            areas,
            [PixelRect {
                x: 0,
                y: 0,
                width: 64,
                height: 21
            }]
        );
        assert_eq!(screen, reference(image, Scale::Native));
    }
    assert_eq!(stream.statistics().full_updates, 3);
}

#[test]
fn unavailable_partial_support_and_expensive_fragments_choose_full_redraws() {
    for enabled in [false, true] {
        let (mut stream, id) = setup(enabled, Scale::Native);
        let mut screen = Image::new();
        let image = gray(64, &[0; 64 * 7]);
        send(&mut stream, id, image, Damage::Full, &mut screen);
        let mut rects = vec![PixelRect {
            x: 1,
            y: 1,
            width: 1,
            height: 1,
        }];
        if enabled {
            rects.push(PixelRect {
                x: 62,
                y: 1,
                width: 1,
                height: 1,
            });
        }
        let areas = send(
            &mut stream,
            id,
            image,
            Damage::Rectangles(&rects),
            &mut screen,
        );
        assert_eq!(
            areas,
            [PixelRect {
                x: 0,
                y: 0,
                width: 64,
                height: 7
            }]
        );
        assert_eq!(stream.statistics().full_updates, 2);
    }
}

#[test]
fn narrow_repair_fits_without_a_full_width_band_or_full_transfer() {
    let (mut stream, id) = setup(true, Scale::Native);
    let mut screen = Image::new();
    let image = gray(64, &[0; 64 * 35]);
    send(&mut stream, id, image, Damage::Full, &mut screen);
    let area = PixelRect {
        x: 11,
        y: 9,
        width: 1,
        height: 1,
    };
    screen.remove(&(11, 9));
    stream.invalidate_region(id, area).unwrap();
    let max_output_bytes = 64;
    let max_working_bytes = stream
        .working_bytes()
        .strict_add(64 * 35)
        .strict_add(size_of::<PixelRect>())
        .strict_add(4 * 6)
        .strict_add(max_output_bytes);
    stream
        .set_limits(Limits {
            max_working_bytes,
            max_output_bytes,
            ..Limits::default()
        })
        .unwrap();
    let areas = send(&mut stream, id, image, Damage::Rectangles(&[]), &mut screen);
    assert_eq!(
        areas,
        [PixelRect {
            x: 8,
            y: 7,
            width: 4,
            height: 7
        }]
    );
    assert_eq!(screen, reference(image, Scale::Native));
}

#[test]
fn indexed_palette_changes_repaint_every_affected_pixel() {
    let (mut stream, id) = setup(true, Scale::Native);
    let mut screen = Image::new();
    let mut pixels = [0; 64 * 27];
    // A striped background makes the two patches cheaper than a full raster.
    for pixel in pixels.iter_mut().step_by(2) {
        *pixel = 2;
    }
    pixels[12] = 1;
    pixels[64 * 26 + 61] = 1;
    let layout = FrameLayout {
        width: 64,
        height: 27,
        stride: 64,
        format: PixelFormat::Indexed8,
    };
    let initial = [[255, 255, 255, 255], [0, 255, 0, 255], [0, 0, 0, 255]];
    let changed = [[255, 255, 255, 255], [255, 0, 0, 128], [0, 0, 0, 255]];
    send(
        &mut stream,
        id,
        FrameView::new(layout, &pixels, Some(&initial)).unwrap(),
        Damage::Full,
        &mut screen,
    );
    let image = FrameView::new(layout, &pixels, Some(&changed)).unwrap();
    let areas = send(&mut stream, id, image, Damage::Auto, &mut screen);
    assert_eq!(areas.len(), 2);
    assert_eq!(screen, reference(image, Scale::Native));
}

#[test]
fn downsampled_unsampled_source_changes_produce_no_transfer() {
    let (mut stream, id) = setup(true, Scale::Stretch);
    let mut screen = Image::new();
    let mut pixels = [0; 128 * 35];
    send(
        &mut stream,
        id,
        gray(128, &pixels),
        Damage::Full,
        &mut screen,
    );
    pixels[0] = 255;
    let image = gray(128, &pixels);
    stream
        .present(id, image, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(stream.pending_bytes(), b"");
    assert_eq!(screen, reference(image, Scale::Stretch));
    assert!(
        stream.present(id, image, Damage::Auto).unwrap().is_none(),
        "invisible edit must advance the source baseline"
    );
}

#[test]
fn quantized_patch_resumes_without_committing_until_the_last_byte() {
    let (mut stream, id) = setup(true, Scale::Native);
    let mut screen = Image::new();
    let mut pixels: Vec<_> = (0..=255_u8).cycle().take(64 * 29).collect();
    send(
        &mut stream,
        id,
        gray(64, &pixels),
        Damage::Full,
        &mut screen,
    );
    *pixels.last_mut().unwrap() = 0;
    let image = gray(64, &pixels);
    stream
        .present(id, image, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let mut bytes = stream.pending_bytes().to_vec();
    // All four samples in this clipped cell quantise to black.
    assert_eq!(
        bytes,
        b"\x1b[6;18H\x1bP0;1;0q\"1;1;4;1#0;2;0;0;0#0!4@\x1b\\"
    );
    let last = bytes.pop().unwrap();
    stream.advance(bytes.len()).unwrap();
    assert_eq!(stream.statistics().partial_updates, 0);
    assert_eq!(stream.pending_bytes(), [last]);
    bytes.push(last);
    stream.advance(1).unwrap();
    assert_eq!(stream.statistics().partial_updates, 1);
    assert_eq!(
        paint(&bytes, &mut screen),
        [PixelRect {
            x: 60,
            y: 28,
            width: 4,
            height: 1
        }]
    );
    assert_eq!(screen, reference(image, Scale::Native));
}

#[test]
fn partial_redraws_match_full_at_both_palette_sizes() {
    for depth in [ColourDepth::Colours16, ColourDepth::Colours256] {
        sequence::check(
            || configured(true, Scale::Native, depth, CELL),
            |bytes, screen| {
                paint(bytes, screen);
            },
        );
    }
}

#[test]
fn replacement_at_every_byte_boundary() {
    sequence::replacement(
        || setup(true, Scale::Native),
        |bytes, screen| {
            paint(bytes, screen);
        },
        4096,
    );
}

#[test]
fn one_cell_with_128_distinct_registers_fits_the_documented_budget() {
    let cell = CellMetrics {
        width: 8,
        height: 16,
    };
    let (mut stream, id) = configured(true, Scale::Native, ColourDepth::Colours256, cell);
    let layout = FrameLayout {
        width: 8,
        height: 32,
        stride: 8,
        format: PixelFormat::Indexed8,
    };
    // Each sample in the lower cell needs its own register across three bands.
    let palette: Vec<_> = (0..=255u8).map(|i| [i << 4, i & 0xf0, 255, 255]).collect();
    let mut pixels: Vec<_> = (0..=255u8).collect();
    *pixels.last_mut().unwrap() = 0;
    let base = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    super::encode(&mut stream, id, base).unwrap();
    assert!(
        stream.pending_bytes().len() > 4096,
        "a full redraw must exceed the budget"
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    stream
        .set_limits(Limits {
            max_output_bytes: 4096,
            ..stream.limits()
        })
        .unwrap();
    *pixels.last_mut().unwrap() = 255;
    let frame = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    super::encode(&mut stream, id, frame).unwrap();
    let bytes = stream.pending_bytes();
    assert!(bytes.len() <= 4096, "single-cell update exceeded 4 KiB");
    let mut image = Image::new();
    let rects = decoder::paint_with_cell(bytes, &mut image, cell);
    assert_eq!(
        rects,
        [PixelRect {
            x: 0,
            y: 16,
            width: 8,
            height: 16
        }]
    );
    assert_eq!(
        image
            .values()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        128
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_eq!(stream.statistics().partial_updates, 1);
}
