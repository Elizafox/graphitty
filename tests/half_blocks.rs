//! Half-block rendering through the public presentation and transport APIs.
#[path = "support/ansi.rs"]
mod ansi;
#[path = "half_blocks/decoder.rs"]
mod decoder;
#[path = "support/sequence.rs"]
mod sequence;

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth, Confinement,
    Damage, EncodeError, FrameLayout, FrameView, LimitError, Limits, PixelFormat, PixelRect,
    PlacementSupport, Scale, ShutdownMode, Surface, SurfaceId, SurfaceStream,
};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

fn capabilities(depth: ColourDepth) -> Capabilities {
    Capabilities {
        half_blocks: Some(BackendCapabilities {
            colour_depth: depth,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: true,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    }
}

fn setup(depth: ColourDepth, columns: usize, rows: usize) -> (SurfaceStream, SurfaceId) {
    let selected = capabilities(depth)
        .select(Backend::HalfBlocks, &[])
        .unwrap();
    let mut stream = SurfaceStream::with_backend(selected).unwrap();
    let id = stream
        .add_surface(Surface::new(
            CellRect {
                column: 2,
                row: 1,
                columns,
                rows,
            },
            Scale::Stretch,
        ))
        .unwrap();
    (stream, id)
}

fn rgb(width: usize, pixels: &[[u8; 3]]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width,
            height: pixels.len().strict_div(width),
            stride: width.strict_mul(3),
            format: PixelFormat::Rgb888,
        },
        pixels.as_flattened(),
        None,
    )
    .unwrap()
}

fn render(
    stream: &mut SurfaceStream,
    id: SurfaceId,
    frame: FrameView<'_>,
) -> Result<(), EncodeError> {
    stream
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
}

#[test]
fn half_blocks_matches_explicit_truecolour_selection() {
    fn draw_and_clear(mut stream: SurfaceStream, id: SurfaceId) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut pixels = [RED, RED, RED, RED, BLUE, BLUE, BLUE, BLUE];
        render(&mut stream, id, rgb(4, &pixels)).unwrap();
        stream.write_to(&mut bytes).unwrap();

        pixels[1] = [12, 34, 56];
        render(&mut stream, id, rgb(4, &pixels)).unwrap();
        stream.write_to(&mut bytes).unwrap();
        assert_eq!(stream.statistics().partial_updates, 1);

        stream
            .shutdown(ShutdownMode::Clear)
            .write_to(&mut bytes)
            .unwrap();
        bytes
    }

    let (explicit, id) = setup(ColourDepth::TrueColour, 4, 1);
    let mut stream = SurfaceStream::half_blocks().unwrap();
    assert_eq!(stream.backend(), explicit.backend());
    let surface = stream.add_surface(*explicit.surface(id).unwrap()).unwrap();
    assert_eq!(
        draw_and_clear(stream, surface),
        draw_and_clear(explicit, id)
    );
}

#[test]
fn direct_colour_reuses_attributes_and_solid_glyphs() {
    let (mut stream, id) = setup(ColourDepth::TrueColour, 5, 1);
    // Swapped colours, foreground solid, background solid and one new colour.
    let frame = rgb(
        5,
        &[RED, BLUE, RED, BLUE, RED, BLUE, RED, RED, BLUE, [4, 5, 6]],
    );
    render(&mut stream, id, frame).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[2;3H\x1b[0;38;2;255;0;0;48;2;0;0;255m▀▄█ \x1b[48;2;4;5;6m▀\x1b[0m\x1b[7G".as_bytes()
    );
    assert_eq!(stream.statistics().commands, 7);
}

#[test]
fn indexed_colour_chooses_cube_and_gray_ramp_after_compositing() {
    let (mut stream, id) = setup(ColourDepth::Colours256, 2, 1);
    let frame = FrameView::new(
        FrameLayout {
            width: 2,
            height: 2,
            stride: 8,
            format: PixelFormat::Rgba8888,
        },
        &[
            255, 0, 0, 255, 255, 255, 255, 128, 0, 0, 255, 255, 255, 255, 255, 0,
        ],
        None,
    )
    .unwrap();
    render(&mut stream, id, frame).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[2;3H\x1b[0;38;5;196;48;5;21m▀\x1b[38;5;244;48;5;16m▀\x1b[0m\x1b[4G".as_bytes()
    );
}

#[test]
fn adjacent_solids_use_one_background_run() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 4, 1);
    render(&mut stream, id, rgb(1, &[[128, 0, 0]])).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[2;3H\x1b[0;41m    \x1b[0m\x1b[6G"
    );
}

#[test]
fn bottom_right_uses_absolute_rows_and_cancels_delayed_wrap() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 3, 2);
    let frame = rgb(
        3,
        &[
            RED, BLUE, RED, BLUE, RED, BLUE, BLUE, RED, BLUE, RED, BLUE, RED,
        ],
    );
    render(&mut stream, id, frame).unwrap();
    let expected = "\x1b[2;3H\x1b[0;91;104m▀▄▀\x1b[3;3H▄▀▄\x1b[0m\x1b[5G";
    assert_eq!(stream.pending_bytes(), expected.as_bytes());
    assert_eq!(stream.statistics().commands, 7);
    // An arbitrary write may even stop in the middle of a block glyph.
    let mut received = Vec::new();
    while let Some(byte) = stream.pending_bytes().first() {
        received.push(*byte);
        stream.advance(1).unwrap();
    }
    assert_eq!(received, expected.as_bytes());
    assert!(stream.present(id, frame, Damage::Auto).unwrap().is_none());
}

#[test]
fn scaled_partial_damage_reconstructs_the_other_half_only_in_affected_cells() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 4, 1);
    render(&mut stream, id, rgb(2, &[RED, RED, BLUE, BLUE])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    render(&mut stream, id, rgb(2, &[RED, RED, [0, 255, 0], BLUE])).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[2;3H\x1b[0;91;102m▀▀\x1b[0m".as_bytes()
    );
}

#[test]
fn downsampled_damage_can_commit_without_output() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 1, 1);
    render(&mut stream, id, rgb(3, &[RED, BLUE, RED])).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[2;3H\x1b[0;104m \x1b[0m\x1b[3G"
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    let changed = rgb(3, &[BLUE, BLUE, RED]);
    render(&mut stream, id, changed).unwrap();
    assert_eq!(stream.pending_bytes(), b"");
    assert!(stream.present(id, changed, Damage::Auto).unwrap().is_none());
}

#[test]
fn background_change_during_a_write_repaints_the_retained_alpha() {
    let (mut stream, id) = setup(ColourDepth::TrueColour, 1, 1);
    let layout = FrameLayout {
        width: 1,
        height: 2,
        stride: 4,
        format: PixelFormat::Rgba8888,
    };
    let frame = FrameView::new(layout, &[255, 0, 0, 128, 0, 255, 0, 0], None).unwrap();
    render(&mut stream, id, frame).unwrap();
    stream.advance(1).unwrap();
    let mut surface = *stream.surface(id).unwrap();
    surface.background = BLUE;
    stream.reconfigure_surface(id, surface).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "[2;3H\x1b[0;38;2;128;0;0;48;2;0;0;0m▀\x1b[0m\x1b[3G".as_bytes()
    );
    stream.write_to(&mut std::io::sink()).unwrap();

    let repaint = stream.next_presentation().unwrap().unwrap();
    assert_eq!(repaint.damage(), Damage::Full);
    assert_eq!(repaint.background(), BLUE);
    repaint.encode().unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[2;3H\x1b[0;38;2;128;0;127;48;2;0;0;255m▀\x1b[0m\x1b[3G".as_bytes()
    );
    assert_eq!(stream.surface(id).unwrap().background, [0; 3]);
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_eq!(stream.surface(id).unwrap().background, BLUE);

    // These opaque pixels match the previous composite only over blue.
    let opaque = FrameView::new(layout, &[128, 0, 127, 255, 0, 0, 255, 255], None).unwrap();
    render(&mut stream, id, opaque).unwrap();
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn native_odd_height_pads_the_bottom_half() {
    let mut reports = capabilities(ColourDepth::Colours16);
    reports.cell_metrics = Some(CellMetrics {
        width: 1,
        height: 2,
    });
    let mut stream =
        SurfaceStream::with_backend(reports.select(Backend::HalfBlocks, &[]).unwrap()).unwrap();
    let id = stream
        .add_surface(Surface::new(
            CellRect {
                column: 1,
                row: 0,
                columns: 1,
                rows: 2,
            },
            Scale::Native,
        ))
        .unwrap();
    render(&mut stream, id, rgb(1, &[RED, BLUE, RED])).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[1;2H\x1b[0;91;104m▀\x1b[2;2H\x1b[40m▀\x1b[0m\x1b[2G".as_bytes()
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    let mut surface = *stream.surface(id).unwrap();
    surface.background = BLUE;
    stream.reconfigure_surface(id, surface).unwrap();
    stream
        .next_presentation()
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[1;2H\x1b[0;91;104m▀\x1b[2;2H▀\x1b[0m\x1b[2G".as_bytes()
    );
}

#[test]
fn budget_failures_leave_output_and_baseline_untouched() {
    let (mut stream, id) = setup(ColourDepth::TrueColour, 2, 1);
    let frame = rgb(1, &[RED, BLUE]);
    let expected = "\x1b[2;3H\x1b[0;38;2;255;0;0;48;2;0;0;255m▀▀\x1b[0m\x1b[4G".as_bytes();
    let size = expected.len();
    let slots = stream.working_bytes();
    for (max_output_bytes, max_working_bytes, reason) in [
        (size - 1, slots + 6 + size, LimitError::OutputBytes),
        (size, slots + 6 + size - 1, LimitError::WorkingBytes),
    ] {
        stream
            .set_limits(Limits {
                max_working_bytes,
                max_output_bytes,
                ..Limits::default()
            })
            .unwrap();
        assert_eq!(
            render(&mut stream, id, frame),
            Err(EncodeError::Limit(reason))
        );
        assert_eq!(stream.pending_bytes(), b"");
        assert_eq!(stream.working_bytes(), slots);
        assert_eq!(stream.statistics().bytes_encoded, 0);
    }
    stream
        .set_limits(Limits {
            max_output_bytes: size,
            max_working_bytes: slots + 6 + size,
            ..Limits::default()
        })
        .unwrap();
    render(&mut stream, id, frame).unwrap();
    assert_eq!(stream.pending_bytes(), expected);
}

#[test]
fn missing_backend_or_sixel_metrics_never_emit_half_blocks() {
    let mut reports = capabilities(ColourDepth::TrueColour);
    reports.sixel = reports.half_blocks;
    for (stream, error) in [
        (
            SurfaceStream::new(None, Confinement::Strict),
            EncodeError::NoBackend,
        ),
        (
            SurfaceStream::with_backend(reports.select(Backend::Sixel, &[]).unwrap()),
            EncodeError::UnsupportedPlacement,
        ),
    ] {
        let mut stream = stream.unwrap();
        let id = stream
            .add_surface(Surface::new(
                CellRect {
                    column: 0,
                    row: 0,
                    columns: 1,
                    rows: 1,
                },
                Scale::Stretch,
            ))
            .unwrap();
        assert_eq!(render(&mut stream, id, rgb(1, &[RED])), Err(error));
        assert_eq!(stream.pending_bytes(), b"");
        assert_eq!(stream.statistics().transmitted, 0);
    }
}

#[test]
fn subcell_origins_cannot_be_rounded_into_a_neighbouring_cell() {
    let mut reports = capabilities(ColourDepth::TrueColour);
    reports.half_blocks.as_mut().unwrap().placement = PlacementSupport::PixelOffsets;
    reports.cell_metrics = Some(CellMetrics {
        width: 8,
        height: 16,
    });
    let mut stream =
        SurfaceStream::with_backend(reports.select(Backend::HalfBlocks, &[]).unwrap()).unwrap();
    let mut surface = Surface::new(
        CellRect {
            column: 0,
            row: 0,
            columns: 1,
            rows: 1,
        },
        Scale::Stretch,
    );
    surface.offset.x = 1;
    let id = stream.add_surface(surface).unwrap();
    assert_eq!(
        render(&mut stream, id, rgb(1, &[RED])),
        Err(EncodeError::UnsupportedPlacement)
    );
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn waiting_replacement_reuses_selected_backend_after_short_write() {
    use graphitty::{Backpressure::KeepLatest, SubmitOutcome};
    let (mut stream, id) = setup(ColourDepth::Colours16, 1, 1);
    render(&mut stream, id, rgb(1, &[RED, BLUE])).unwrap();
    let mut bytes = stream.pending_bytes().split_at(2).0.to_vec();
    stream.advance(2).unwrap();
    assert_eq!(
        stream.submit(id, rgb(1, &[RED, RED]), Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Queued)
    );
    let latest = rgb(1, &[BLUE, RED]);
    assert_eq!(
        stream.submit(id, latest, Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Replaced)
    );
    stream.write_to(&mut bytes).unwrap();
    stream
        .next_presentation()
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    stream.write_to(&mut bytes).unwrap();
    assert_eq!(
        bytes,
        concat!(
            "\x1b[2;3H\x1b[0;91;104m▀\x1b[0m\x1b[3G",
            "\x1b[2;3H\x1b[0;94;101m▀\x1b[0m\x1b[3G"
        )
        .as_bytes()
    );
    assert!(stream.present(id, latest, Damage::Auto).unwrap().is_none());
}

fn pixel(x: usize, y: usize) -> PixelRect {
    PixelRect {
        x,
        y,
        width: 1,
        height: 1,
    }
}

#[test]
fn sparse_damage_and_single_pixel_budget() {
    let (mut stream, id) = setup(ColourDepth::TrueColour, 40, 5);
    let mut pixels = [[254, 253, 252]; 400];
    render(&mut stream, id, rgb(40, &pixels)).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    pixels[0] = BLUE;
    pixels[399] = RED;
    let update = stream
        .present(id, rgb(40, &pixels), Damage::Auto)
        .unwrap()
        .unwrap();
    assert_eq!(
        update.damage(),
        Damage::Rectangles(&[pixel(0, 0), pixel(39, 9)])
    );
    update.encode().unwrap();
    let bytes = std::str::from_utf8(stream.pending_bytes()).unwrap();
    assert_eq!(bytes.matches(['▀', '▄']).count(), 2);
    assert!(bytes.contains("\x1b[6;42H"));
    stream.write_to(&mut std::io::sink()).unwrap();
    pixels[399] = [251, 250, 249];
    stream
        .set_limits(Limits {
            max_output_bytes: 72,
            ..Limits::default()
        })
        .unwrap();
    render(&mut stream, id, rgb(40, &pixels)).unwrap();
    assert!(stream.pending_bytes().len() <= 72);
    assert!(stream.pending_bytes().ends_with(b"\x1b[42G"));
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_eq!(stream.statistics().partial_updates, 2);
    assert!(
        stream
            .present(id, rgb(40, &pixels), Damage::Auto)
            .unwrap()
            .is_none()
    );
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn aligned_explicit_halves_are_drawn_once_even_if_unchanged() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 16, 1);
    let frame = rgb(16, &[RED; 32]);
    render(&mut stream, id, frame).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    stream
        .present(
            id,
            frame,
            Damage::Rectangles(&[pixel(5, 1), pixel(5, 0), pixel(5, 0)]),
        )
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(stream.pending_bytes(), b"\x1b[2;8H\x1b[0;101m \x1b[0m");
}

#[test]
fn fragmented_changes_choose_cheaper_full_transfer_even_under_a_tight_limit() {
    let expected = b"\x1b[2;3H\x1b[0;101m          \x1b[0m\x1b[12G";
    for budget in [usize::MAX, expected.len()] {
        let (mut stream, id) = setup(ColourDepth::Colours16, 10, 1);
        let mut before = [RED; 20];
        before[0] = BLUE;
        before[7] = BLUE;
        before[9] = BLUE;
        // Separate tiles, with only one unchanged column between runs.
        render(&mut stream, id, rgb(10, &before)).unwrap();
        stream.write_to(&mut std::io::sink()).unwrap();
        stream
            .set_limits(Limits {
                max_output_bytes: budget,
                ..Limits::default()
            })
            .unwrap();
        render(&mut stream, id, rgb(10, &[RED; 20])).unwrap();
        assert_eq!(stream.pending_bytes(), expected);
        stream.write_to(&mut std::io::sink()).unwrap();
        assert_eq!(stream.statistics().full_updates, 2);
    }
}

#[test]
fn quantised_aliases_are_silent_only_for_automatic_damage() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 1, 1);
    render(&mut stream, id, rgb(1, &[RED])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    let frame = rgb(1, &[[254, 0, 0]]);
    render(&mut stream, id, frame).unwrap();
    assert_eq!(stream.pending_bytes(), b"");
    assert!(stream.present(id, frame, Damage::Auto).unwrap().is_none());
    stream
        .present(id, frame, Damage::Full)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_ne!(stream.pending_bytes(), b"");
}

#[test]
fn invalidation_repairs_retained_halves_after_encoding_failure() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 4, 1);
    let frame = rgb(4, &[RED, RED, RED, RED, BLUE, BLUE, BLUE, BLUE]);
    render(&mut stream, id, frame).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    stream.invalidate_region(id, pixel(1, 1)).unwrap();
    stream
        .set_limits(Limits {
            max_output_bytes: 1,
            ..stream.limits()
        })
        .unwrap();
    assert_eq!(
        render(&mut stream, id, frame),
        Err(EncodeError::Limit(LimitError::OutputBytes))
    );
    stream.set_limits(Limits::default()).unwrap();
    let ignored = rgb(4, &[BLUE; 8]);
    stream
        .present(id, ignored, Damage::Rectangles(&[]))
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        "\x1b[2;4H\x1b[0;91;104m▀\x1b[0m".as_bytes()
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    assert!(stream.present(id, frame, Damage::Auto).unwrap().is_none());
}

#[test]
fn relocation_blanks_only_vacated_cells_and_retries_the_whole_transfer() {
    let (mut stream, id) = setup(ColourDepth::Colours16, 4, 1);
    render(&mut stream, id, rgb(1, &[RED])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    let old = *stream.surface(id).unwrap();
    let mut new = old;
    new.cells.column = 4;
    stream.reconfigure_surface(id, new).unwrap();
    let expected = b"\x1b[0m\x1b[2;3H\x1b[2X\x1b[2;5H\x1b[0;101m    \x1b[0m\x1b[8G";
    stream
        .set_limits(Limits {
            max_output_bytes: expected.len() - 1,
            ..stream.limits()
        })
        .unwrap();
    assert_eq!(
        stream.next_presentation().unwrap().unwrap().encode(),
        Err(EncodeError::Limit(LimitError::OutputBytes))
    );
    assert_eq!(stream.pending_bytes(), b"");
    assert_eq!(stream.surface(id), Ok(&old));
    stream.set_limits(Limits::default()).unwrap();
    stream.reconfigure_surface(id, new).unwrap();
    stream
        .next_presentation()
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(stream.pending_bytes(), expected);
    stream.advance(expected.len() - 1).unwrap();
    assert_eq!(stream.surface(id), Ok(&old));
    stream.advance(1).unwrap();
    assert_eq!(stream.surface(id), Ok(&new));
}

#[test]
fn native_source_shrink_reports_only_old_image_cells_without_cleanup() {
    let mut reports = capabilities(ColourDepth::Colours16);
    reports.cell_metrics = Some(CellMetrics {
        width: 1,
        height: 2,
    });
    reports.half_blocks.as_mut().unwrap().cleanup = false;
    let mut stream =
        SurfaceStream::with_backend(reports.select(Backend::HalfBlocks, &[]).unwrap()).unwrap();
    let cells = CellRect {
        column: 0,
        row: 0,
        columns: 7,
        rows: 1,
    };
    let id = stream
        .add_surface(Surface::new(cells, Scale::Native))
        .unwrap();
    render(&mut stream, id, rgb(5, &[BLUE; 10])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    let update = stream
        .present(id, rgb(1, &[RED, RED]), Damage::Auto)
        .unwrap()
        .unwrap();
    assert!(update.vacated_cells().eq([
        CellRect {
            column: 1,
            columns: 2,
            ..cells
        },
        CellRect {
            column: 4,
            columns: 2,
            ..cells
        }
    ]));
    update.encode().unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[1;4H\x1b[0;101m \x1b[0m\x1b[4G"
    );
}
