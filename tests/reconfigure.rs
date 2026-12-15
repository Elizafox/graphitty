//! Reservation lifetimes and geometry changes across transport boundaries.
use graphitty::{
    Backpressure::KeepLatest, CellMetrics, CellRect, Confinement, Damage, FrameLayout, FrameView,
    LimitError, Limits, PixelFormat, PixelRect, Placement, PresentError, Scale, SubmitOutcome,
    Surface, SurfaceError, SurfaceStream,
};

fn surface(column: usize, row: usize, columns: usize, rows: usize) -> Surface {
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

fn frame(pixels: &[u8]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width: pixels.len(),
            height: 1,
            stride: pixels.len(),
            format: PixelFormat::Gray8,
        },
        pixels,
        None,
    )
    .unwrap()
}

#[test]
fn chained_moves_keep_each_reservation_until_its_last_byte() {
    let mut stream = SurfaceStream::new(None, Confinement::Strict).unwrap();
    let first = surface(0, 0, 3, 1);
    let second = surface(2, 0, 3, 1);
    let third = surface(6, 0, 2, 1);
    let id = stream.add_surface(first).unwrap();
    let image = frame(&[1, 2, 3]);
    stream
        .present(id, image, Damage::Auto)
        .unwrap()
        .unwrap()
        .queue_output(vec![1, 2, 3])
        .unwrap();
    stream.advance(1).unwrap();
    stream.reconfigure_surface(id, second).unwrap();
    assert_eq!(stream.pending_bytes(), &[2, 3]);
    assert_eq!(stream.surface(id), Ok(&first));
    assert_eq!(
        stream.placement(id, image.layout()),
        Ok(Placement::Cells(second.cells))
    );
    assert!(matches!(
        stream.next_presentation(),
        Err(PresentError::OutputPending)
    ));
    stream.advance(2).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Full);
    assert_eq!(update.placement(), Placement::Cells(second.cells));
    assert!(update.vacated_cells().eq([surface(0, 0, 2, 1).cells]));
    update.queue_output(vec![4, 5]).unwrap();
    stream.advance(1).unwrap();
    stream.reconfigure_surface(id, third).unwrap();
    for column in [0, 4, 6] {
        assert_eq!(
            stream.add_surface(surface(column, 0, 1, 1)),
            Err(SurfaceError::Overlap(id))
        );
    }
    stream.advance(1).unwrap();
    assert_eq!(stream.surface(id), Ok(&second));
    stream.add_surface(surface(0, 0, 2, 1)).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert!(update.vacated_cells().eq([second.cells]));
    update.commit();
    assert_eq!(stream.surface(id), Ok(&third));
    stream.add_surface(second).unwrap();
    assert!(stream.present(id, image, Damage::Auto).unwrap().is_none());
    assert_eq!(stream.statistics().transmitted, 3);
    assert_eq!(stream.statistics().dropped, 0);
}

#[test]
fn waiting_edits_keep_their_image_and_fifo_position_when_resized() {
    let mut stream = SurfaceStream::new(None, Confinement::Strict).unwrap();
    let a = stream.add_surface(surface(0, 0, 6, 5)).unwrap();
    let b = stream.add_surface(surface(6, 0, 1, 1)).unwrap();
    let image = frame(&[1, 2, 3]);
    stream
        .present(a, image, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    let patch = [PixelRect {
        x: 1,
        y: 0,
        width: 1,
        height: 1,
    }];
    stream
        .submit(a, frame(&[9, 8, 7]), Damage::Rectangles(&patch), KeepLatest)
        .unwrap();
    stream.submit(b, image, Damage::Full, KeepLatest).unwrap();
    assert_eq!(
        stream.reconfigure_surface(a, surface(5, 0, 2, 2)),
        Err(SurfaceError::Overlap(b))
    );
    let smaller = surface(1, 1, 3, 2);
    stream.reconfigure_surface(a, smaller).unwrap();
    assert_eq!(stream.waiting_count(), 2);
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.surface(), a);
    assert_eq!(update.frame().rows().next(), Some(&[1, 8, 3][..]));
    assert_eq!(update.damage(), Damage::Full);
    assert!(update.vacated_cells().eq([
        surface(0, 0, 6, 1).cells,
        surface(0, 1, 1, 2).cells,
        surface(4, 1, 2, 2).cells,
        surface(0, 3, 6, 2).cells
    ]));
    update.commit();
    stream.next_presentation().unwrap().unwrap().commit();
    stream.reconfigure_surface(a, surface(0, 0, 6, 5)).unwrap();
    assert_eq!(
        stream.submit(a, frame(&[1, 8, 3]), Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Replaced)
    );
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Full);
    assert_eq!(update.vacated_cells().next(), None);
    update.commit();
}

#[test]
fn invalid_or_unaffordable_changes_are_atomic() {
    let mut stream = SurfaceStream::new(
        Some(CellMetrics {
            width: 1,
            height: 1,
        }),
        Confinement::Strict,
    )
    .unwrap();
    let id = stream.add_surface(surface(1, 0, 1, 1)).unwrap();
    let mut target = surface(2, 0, 3, 1);
    target.scale = Scale::Native;
    stream.reconfigure_surface(id, target).unwrap();
    assert_eq!(stream.surface(id), Ok(&target));
    assert_eq!(stream.waiting_count(), 0);
    let image = frame(&[1, 2, 3]);
    stream
        .present(id, image, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    let mut small = target;
    small.cells.columns = 2;
    assert_eq!(
        stream.reconfigure_surface(id, small),
        Err(SurfaceError::DoesNotFit)
    );
    assert_eq!(
        stream.reconfigure_surface(id, surface(usize::MAX, 0, 1, 1)),
        Err(SurfaceError::Overflow)
    );
    stream
        .set_limits(Limits {
            max_working_bytes: stream.working_bytes(),
            ..stream.limits()
        })
        .unwrap();
    assert_eq!(
        stream.reconfigure_surface(id, surface(10, 0, 1, 1)),
        Err(SurfaceError::Limit(LimitError::WorkingBytes))
    );
    assert_eq!(stream.surface(id), Ok(&target));
    assert_eq!(stream.waiting_count(), 0);
    assert!(stream.present(id, image, Damage::Auto).unwrap().is_none());
}
