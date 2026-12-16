//! Wire-level bounds. Terminal-specific observations are in the crate documentation.
use super::{encode, row};
use graphitty::{
    Alignment, Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, EncodeError, LimitError, Limits, PixelFormat, PlacementSupport, Scale,
    ShutdownError, ShutdownMode, Surface, SurfaceError, SurfaceStream,
};

fn stream(confinement: Confinement, cleanup: bool) -> SurfaceStream {
    let reports = Capabilities {
        cell_metrics: Some(CellMetrics {
            width: 6,
            height: 13,
        }),
        sixel: Some(BackendCapabilities {
            colour_depth: ColourDepth::Colours16,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup,
            confinement,
        }),
        ..Capabilities::default()
    };
    SurfaceStream::with_backend(reports.select(Backend::Sixel, &[]).unwrap()).unwrap()
}

fn area(column: usize, row: usize, columns: usize, rows: usize) -> Surface {
    Surface::new(
        CellRect {
            column,
            row,
            columns,
            rows,
        },
        Scale::Stretch,
    )
}

#[test]
fn strict_surfaces_require_a_host_guarantee_before_reservation_or_move() {
    let mut stream = stream(Confinement::BestEffort, false);
    let strict = area(4, 3, 5, 2);
    assert_eq!(stream.add_surface(strict), Err(SurfaceError::CannotConfine));
    let id = stream
        .add_surface(Surface {
            confinement: Confinement::BestEffort,
            ..strict
        })
        .unwrap();
    assert_eq!(
        stream.reconfigure_surface(id, strict),
        Err(SurfaceError::CannotConfine)
    );
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn overlapping_move_blanks_only_the_owned_cells_then_redraws_and_commits() {
    let mut stream = stream(Confinement::Strict, true);
    let old = area(4, 3, 5, 2);
    let new = area(3, 4, 4, 2);
    let id = stream.add_surface(old).unwrap();
    let neighbour = stream.add_surface(area(9, 3, 3, 2)).unwrap();
    encode(
        &mut stream,
        neighbour,
        row(PixelFormat::Rgb888, &[0, 255, 0]),
    )
    .unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    encode(&mut stream, id, row(PixelFormat::Rgb888, &[255, 0, 0])).unwrap();
    stream.advance(1).unwrap();
    stream.reconfigure_surface(id, new).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    let commands = stream.statistics().commands;
    let expected = concat!(
        "\x1b[0m\x1b[4;5H     \x1b[5;5H     \x1b[4;5H",
        "\x1b[5;4H\x1bP0;1;0q\"1;1;24;26#0;2;100;0;0#0!24~-#0!24~-#0!24~-#0!24~-#0!24B\x1b\\"
    )
    .as_bytes();
    stream
        .set_limits(Limits {
            max_output_bytes: expected.len().strict_sub(1),
            ..Limits::default()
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
    assert_eq!(stream.statistics().commands, commands.strict_add(8));
    stream.advance(expected.len().strict_sub(1)).unwrap();
    assert_eq!(stream.surface(id), Ok(&old));
    stream.advance(1).unwrap();
    assert_eq!(stream.surface(id), Ok(&new));
    assert!(
        stream
            .present(
                neighbour,
                row(PixelFormat::Rgb888, &[0, 255, 0]),
                Damage::Auto
            )
            .unwrap()
            .is_none(),
        "neighbour remains valid"
    );
}

#[test]
fn removal_blanks_only_cells_occupied_by_the_native_image() {
    let mut stream = stream(Confinement::Strict, true);
    let reservation = Surface {
        scale: Scale::Native,
        horizontal: Alignment::Start,
        vertical: Alignment::Start,
        ..area(4, 3, 5, 2)
    };
    let id = stream.add_surface(reservation).unwrap();
    // Seven pixels cover one whole cell and the first column of the next.
    encode(&mut stream, id, row(PixelFormat::Gray8, &[255; 7])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_eq!(stream.removal_cells(id), Ok(Some(area(4, 3, 2, 1).cells)));
    stream.remove_surface(id).unwrap();
    assert_eq!(stream.pending_bytes(), b"\x1b[0m\x1b[4;5H  \x1b[4;5H");
    assert_eq!(
        stream.add_surface(area(8, 4, 1, 1)),
        Err(SurfaceError::Overlap(id))
    );
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_ne!(stream.add_surface(reservation).unwrap(), id);
}

#[test]
fn shrink_within_one_cell_erases_stale_pixels_but_skips_unused_margins() {
    let mut stream = stream(Confinement::Strict, true);
    let id = stream
        .add_surface(Surface {
            scale: Scale::Native,
            horizontal: Alignment::Start,
            vertical: Alignment::Start,
            ..area(1, 2, 3, 2)
        })
        .unwrap();
    encode(&mut stream, id, row(PixelFormat::Gray8, &[255; 6])).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    encode(&mut stream, id, row(PixelFormat::Gray8, &[0; 2])).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[0m\x1b[3;2H \x1b[3;2H\x1b[3;2H\x1bP0;1;0q\"1;1;2;1#0;2;0;0;0#0@@\x1b\\"
    );
    stream.advance(stream.pending_bytes().len()).unwrap();
    let mut shutdown = stream.shutdown(ShutdownMode::Clear);
    assert_eq!(
        shutdown.pending_bytes().unwrap(),
        b"\x1b[0m\x1b[3;2H \x1b[3;2H"
    );
}

#[test]
fn clear_finishes_the_raster_before_resumable_right_margin_cleanup() {
    let mut stream = stream(Confinement::Strict, true);
    let id = stream.add_surface(area(36, 12, 4, 1)).unwrap();
    encode(&mut stream, id, row(PixelFormat::Gray8, &[255])).unwrap();
    stream
        .advance(stream.pending_bytes().len().strict_sub(1))
        .unwrap();
    let mut shutdown = stream.shutdown(ShutdownMode::Clear);
    assert_eq!(shutdown.pending_bytes().unwrap(), b"\\");
    shutdown.advance(1).unwrap();
    let expected = b"\x1b[0m\x1b[13;37H    \x1b[13;37H";
    shutdown
        .set_limits(Limits {
            max_output_bytes: expected.len().strict_sub(1),
            ..Limits::default()
        })
        .unwrap();
    assert!(
        matches!(
            shutdown.pending_bytes(),
            Err(ShutdownError::Encode(EncodeError::Limit(
                LimitError::OutputBytes
            )))
        ),
        "clear must be atomic on budget failure"
    );
    shutdown.set_limits(Limits::default()).unwrap();
    for i in 0..expected.len() {
        assert_eq!(shutdown.pending_bytes().unwrap(), expected.split_at(i).1);
        shutdown.advance(1).unwrap();
    }
    assert_eq!(shutdown.pending_bytes().unwrap(), b"");
    assert_eq!(shutdown.working_bytes(), 0);
}

#[test]
fn without_cleanup_the_caller_owns_vacated_cells() {
    let mut stream = stream(Confinement::Strict, false);
    let old = area(0, 0, 1, 1);
    let id = stream.add_surface(old).unwrap();
    encode(&mut stream, id, row(PixelFormat::Gray8, &[255])).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    stream.reconfigure_surface(id, area(1, 2, 1, 1)).unwrap();
    let before = stream.statistics();
    assert_eq!(
        stream.remove_surface(id),
        Err(SurfaceError::CleanupRequired)
    );
    assert_eq!(stream.statistics(), before);
    assert_eq!(stream.surface(id), Ok(&old));
    let update = stream.next_presentation().unwrap().unwrap();
    assert!(
        update.vacated_cells().eq([old.cells]),
        "report the old footprint"
    );
    update.encode().unwrap();
    assert!(
        stream.pending_bytes().starts_with(b"\x1b[3;2H\x1bP"),
        "no cleanup prefix"
    );
    stream.advance(1).unwrap();
    let suffix = stream.pending_bytes().to_vec();
    assert_eq!(
        stream.remove_surface(id),
        Err(SurfaceError::CleanupRequired)
    );
    assert_eq!(stream.pending_bytes(), suffix);
    stream.advance(suffix.len()).unwrap();
    assert_eq!(stream.surface(id), Ok(&area(1, 2, 1, 1)));
    let mut shutdown = stream.shutdown(ShutdownMode::Clear);
    assert!(
        matches!(
            shutdown.pending_bytes(),
            Err(ShutdownError::CleanupUnsupported(Backend::Sixel))
        ),
        "unsupported cleanup must be explicit"
    );
}
