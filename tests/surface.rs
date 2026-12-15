//! Surface reservations, scaling and placement bounds.
use graphitty::{
    Alignment, CellMetrics, CellRect, Confinement, FrameLayout, PixelFormat, PixelOffset,
    Placement, Scale, Surface, SurfaceError, SurfaceStream,
};

const CELL: CellMetrics = CellMetrics {
    width: 8,
    height: 16,
};

fn stream() -> SurfaceStream {
    SurfaceStream::new(Some(CELL), Confinement::Strict).unwrap()
}

fn cells(column: usize, row: usize, columns: usize, rows: usize) -> CellRect {
    CellRect {
        column,
        row,
        columns,
        rows,
    }
}

fn source(width: usize, height: usize) -> FrameLayout {
    FrameLayout {
        width,
        height,
        stride: width,
        format: PixelFormat::Gray8,
    }
}

#[test]
fn reservations_cover_margins_but_can_share_edges() {
    let mut output = stream();
    let first = Surface::new(cells(1, 1, 4, 3), Scale::Native);
    let id = output.add_surface(first).unwrap();
    let frame = source(1, 1);
    assert_eq!(
        output.placement(id, frame),
        Ok(Placement::Pixels {
            x: 23,
            y: 39,
            width: 1,
            height: 1
        })
    );
    for rect in [
        cells(0, 0, 2, 2),
        cells(4, 3, 2, 2),
        cells(2, 2, 1, 1),
        cells(0, 0, 6, 5),
    ] {
        assert_eq!(
            output.add_surface(Surface::new(rect, Scale::Stretch)),
            Err(SurfaceError::Overlap(id))
        );
    }
    for rect in [
        cells(0, 1, 1, 3),
        cells(1, 0, 4, 1),
        cells(5, 1, 1, 3),
        cells(1, 4, 4, 1),
    ] {
        let next = output
            .add_surface(Surface::new(rect, Scale::Stretch))
            .unwrap();
        assert_ne!(id, next);
        assert_eq!(output.surface(next).unwrap().cells, rect);
        assert!(output.placement(next, frame).is_ok());
    }
    assert_eq!(output.surface(id), Ok(&first));
}

#[test]
fn foreign_handles_cannot_target_the_same_slot() {
    let surface = Surface::new(cells(0, 0, 1, 1), Scale::Fit);
    let foreign = stream().add_surface(surface).unwrap();
    let mut output = stream();
    let id = output.add_surface(surface).unwrap();
    assert_eq!(
        output.placement(foreign, source(1, 1)),
        Err(SurfaceError::UnknownSurface)
    );
    assert_eq!(
        output.remove_surface(foreign),
        Err(SurfaceError::UnknownSurface)
    );
    assert_eq!(output.surface(id), Ok(&surface));
}

#[test]
fn removing_a_middle_reservation_keeps_neighbouring_handles_valid() {
    let mut output = stream();
    let left = Surface::new(cells(0, 0, 1, 1), Scale::Fit);
    let middle = Surface::new(cells(1, 0, 1, 1), Scale::Fit);
    let right = Surface::new(cells(2, 0, 1, 1), Scale::Fit);
    let a = output.add_surface(left).unwrap();
    let b = output.add_surface(middle).unwrap();
    let c = output.add_surface(right).unwrap();

    output.remove_surface(b).unwrap();
    assert_eq!(output.remove_surface(b), Err(SurfaceError::UnknownSurface));
    assert_eq!(output.add_surface(right), Err(SurfaceError::Overlap(c)));
    output.reconfigure_surface(c, middle).unwrap();
    let replacement = output.add_surface(right).unwrap();
    assert_eq!(
        output.add_surface(right),
        Err(SurfaceError::Overlap(replacement))
    );
    assert_eq!(
        output.reconfigure_surface(b, left),
        Err(SurfaceError::UnknownSurface)
    );
    assert_eq!(
        output.placement(b, source(1, 1)),
        Err(SurfaceError::UnknownSurface)
    );
    assert_eq!(output.surface(a), Ok(&left));
    assert_eq!(output.surface(c), Ok(&middle));
    assert_eq!(output.surface(replacement), Ok(&right));
}

#[test]
fn scale_within_inset_before_aligning() {
    // The inset leaves 21 x 14 pixels at (19, 50).
    for (scale, frame, x, y, width, height) in [
        (Scale::Native, source(6, 4), 26, 55, 6, 4),
        (Scale::Integer, source(6, 4), 20, 51, 18, 12),
        (Scale::Stretch, source(6, 4), 19, 50, 21, 14),
        (Scale::Fit, source(6, 4), 19, 50, 21, 14),
        (Scale::Fit, source(100, 30), 19, 54, 21, 6),
        (Scale::Fit, source(3, 4), 24, 50, 10, 14),
        (Scale::Fit, source(1, 1000), 29, 50, 1, 14),
    ] {
        let mut output = stream();
        let mut surface = Surface::new(cells(2, 3, 3, 1), scale);
        surface.offset = PixelOffset { x: 3, y: 2 };
        let id = output.add_surface(surface).unwrap();
        assert_eq!(
            output.placement(id, frame),
            Ok(Placement::Pixels {
                x,
                y,
                width,
                height
            }),
            "{scale:?}"
        );
    }
}

#[test]
fn alignment_and_size_are_resolved_per_frame() {
    let mut output = stream();
    let mut surface = Surface::new(cells(0, 0, 1, 1), Scale::Native);
    surface.horizontal = Alignment::End;
    surface.vertical = Alignment::Start;
    let id = output.add_surface(surface).unwrap();
    for width in [1, 4, 8] {
        assert_eq!(
            output.placement(id, source(width, 2)),
            Ok(Placement::Pixels {
                x: 8 - width,
                y: 0,
                width,
                height: 2
            })
        );
    }
    assert_eq!(
        output.placement(id, source(0, 1)),
        Err(SurfaceError::EmptySource)
    );
}

#[test]
fn best_effort_relaxes_backend_guarantees_only() {
    let mut output = SurfaceStream::new(Some(CELL), Confinement::BestEffort).unwrap();
    for (column, scale) in [Scale::Native, Scale::Integer].into_iter().enumerate() {
        let mut surface = Surface::new(cells(column, 0, 1, 1), scale);
        assert_eq!(
            output.add_surface(surface),
            Err(SurfaceError::CannotConfine)
        );
        surface.confinement = Confinement::BestEffort;
        let id = output.add_surface(surface).unwrap();
        assert_eq!(output.add_surface(surface), Err(SurfaceError::Overlap(id)));
        for frame in [source(9, 1), source(1, 17)] {
            assert_eq!(output.placement(id, frame), Err(SurfaceError::DoesNotFit));
        }
        assert!(output.placement(id, source(8, 16)).is_ok());
    }
}

#[test]
fn only_whole_cell_stretch_is_defined_without_metrics() {
    let mut output = SurfaceStream::new(None, Confinement::Strict).unwrap();
    let rect = cells(1, 2, 3, 4);
    for scale in [Scale::Fit, Scale::Integer, Scale::Native] {
        assert_eq!(
            output.add_surface(Surface::new(rect, scale)),
            Err(SurfaceError::MissingMetrics)
        );
    }
    let mut surface = Surface::new(rect, Scale::Stretch);
    surface.offset.x = 1;
    assert_eq!(
        output.add_surface(surface),
        Err(SurfaceError::MissingMetrics)
    );
    surface.offset.x = 0;
    let id = output.add_surface(surface).unwrap();
    assert_eq!(
        output.placement(id, source(99, 10)),
        Ok(Placement::Cells(rect))
    );
}

#[test]
fn rejects_invalid_geometry_before_reserving_cells() {
    for metrics in [
        CellMetrics {
            width: 0,
            height: 1,
        },
        CellMetrics {
            width: 1,
            height: 0,
        },
    ] {
        assert_eq!(
            SurfaceStream::new(Some(metrics), Confinement::Strict).unwrap_err(),
            SurfaceError::InvalidMetrics
        );
    }
    let mut output = stream();
    for rect in [cells(0, 0, 0, 1), cells(0, 0, 1, 0)] {
        assert_eq!(
            output.add_surface(Surface::new(rect, Scale::Stretch)),
            Err(SurfaceError::EmptySurface)
        );
    }
    for rect in [
        cells(usize::MAX, 0, 1, 1),
        cells(0, usize::MAX, 1, 1),
        cells(usize::MAX / 8, 0, 1, 1),
        cells(0, 0, 1, usize::MAX),
    ] {
        assert_eq!(
            output.add_surface(Surface::new(rect, Scale::Stretch)),
            Err(SurfaceError::Overflow)
        );
    }
    let mut surface = Surface::new(cells(0, 0, 1, 1), Scale::Stretch);
    for offset in [PixelOffset { x: 8, y: 0 }, PixelOffset { x: 0, y: 16 }] {
        surface.offset = offset;
        assert_eq!(
            output.add_surface(surface),
            Err(SurfaceError::InvalidOffset)
        );
    }
    surface.offset = PixelOffset { x: 7, y: 15 };
    let id = output.add_surface(surface).unwrap();
    assert_eq!(
        output.placement(id, source(2, 2)),
        Ok(Placement::Pixels {
            x: 7,
            y: 15,
            width: 1,
            height: 1
        })
    );
}

#[test]
fn fit_does_not_overflow_intermediate_products() {
    let mut output = stream();
    let width = usize::MAX / 8 * 8;
    let id = output
        .add_surface(Surface::new(cells(0, 0, width / 8, 1), Scale::Fit))
        .unwrap();
    assert_eq!(
        output.placement(id, source(2, 2)),
        Ok(Placement::Pixels {
            x: (width - 16) / 2,
            y: 0,
            width: 16,
            height: 16
        })
    );
}
