//! Stream-wide limits and accounting at admission and transfer boundaries.

use graphitty::{
    Backpressure::{DropNewest, KeepLatest, Reject},
    CellRect, Confinement, Damage, FrameLayout, FrameView, LimitError, Limits, PixelFormat,
    PixelRect, PresentError, Scale, Statistics, SubmitOutcome, Surface, SurfaceError,
    SurfaceStream,
};

fn stream() -> SurfaceStream {
    SurfaceStream::new(None, Confinement::Strict).unwrap()
}

fn surface(column: usize) -> Surface {
    Surface::new(
        CellRect {
            column,
            row: 0,
            columns: 1,
            rows: 1,
        },
        Scale::Stretch,
    )
}

fn gray(pixels: &[u8]) -> FrameView<'_> {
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

const FIRST: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: 1,
    height: 1,
};

#[test]
fn limits_reject_excess_without_accepting_a_submission() {
    let mut s = stream();
    let limits = Limits {
        max_surfaces: 1,
        max_frame_pixels: 2,
        max_damage_rectangles: 1,
        max_output_bytes: 3,
        ..Limits::default()
    };
    s.set_limits(limits).unwrap();
    let id = s.add_surface(surface(0)).unwrap();
    assert_eq!(
        s.add_surface(surface(1)),
        Err(SurfaceError::Limit(LimitError::Surfaces))
    );
    assert_eq!(
        s.submit(id, gray(&[1, 2, 3]), Damage::Full, Reject),
        Err(PresentError::Limit(LimitError::FramePixels))
    );
    let frame = gray(&[1, 2]);
    assert_eq!(
        s.submit(id, frame, Damage::Rectangles(&[FIRST; 2]), Reject),
        Err(PresentError::Limit(LimitError::DamageRectangles))
    );
    assert_eq!(s.statistics(), Statistics::default());
    let update = s
        .present(id, frame, Damage::Rectangles(&[FIRST]))
        .unwrap()
        .unwrap();
    assert_eq!(update.output_budget(), 3);
    assert_eq!(
        update.queue_output(vec![1; 4]),
        Err(LimitError::OutputBytes)
    );
    assert_eq!(s.pending_bytes(), b"");
    assert_eq!(
        s.statistics(),
        Statistics {
            submitted: 1,
            dropped: 1,
            ..Statistics::default()
        }
    );
    let retry = s.present(id, frame, Damage::Auto).unwrap().unwrap();
    assert_eq!(retry.damage(), Damage::Full);
    retry.queue_output(vec![1; 3]).unwrap();
    s.advance(1).unwrap();
    for (new, error) in [
        (
            Limits {
                max_surfaces: 0,
                ..limits
            },
            LimitError::Surfaces,
        ),
        (
            Limits {
                max_frame_pixels: 1,
                ..limits
            },
            LimitError::FramePixels,
        ),
        (
            Limits {
                max_output_bytes: 2,
                ..limits
            },
            LimitError::OutputBytes,
        ),
        (
            Limits {
                max_working_bytes: s.working_bytes() - 1,
                ..limits
            },
            LimitError::WorkingBytes,
        ),
    ] {
        assert_eq!(s.set_limits(new), Err(error));
        assert_eq!(s.limits(), limits);
        assert_eq!(s.pending_bytes(), [1, 1]);
    }
}

#[test]
fn repeated_removal_reuses_one_reservation_with_no_spare_budget() {
    let mut s = stream();
    let first = s.add_surface(surface(0)).unwrap();
    let budget = s.working_bytes();
    s.set_limits(Limits {
        max_surfaces: 1,
        max_working_bytes: budget,
        ..s.limits()
    })
    .unwrap();

    let mut previous = first;
    for _ in 0..256 {
        s.remove_surface(previous).unwrap();
        assert_eq!(s.surface(previous), Err(SurfaceError::UnknownSurface));
        let current = s.add_surface(surface(0)).unwrap();
        assert_ne!(current, previous);
        assert_eq!(s.remove_surface(first), Err(SurfaceError::UnknownSurface));
        assert_eq!(
            s.invalidate_surface(previous),
            Err(SurfaceError::UnknownSurface)
        );
        assert_eq!(s.surface(current), Ok(&surface(0)));
        assert_eq!(s.working_bytes(), budget);
        assert_eq!(
            s.add_surface(surface(1)),
            Err(SurfaceError::Limit(LimitError::Surfaces))
        );
        previous = current;
    }
    s.remove_surface(previous).unwrap();
    s.set_limits(Limits {
        max_surfaces: 0,
        ..s.limits()
    })
    .unwrap();
    assert_eq!(
        s.add_surface(surface(0)),
        Err(SurfaceError::Limit(LimitError::Surfaces))
    );
    assert_eq!(s.statistics(), Statistics::default());
}

#[test]
fn packed_pixels_palettes_and_metadata_share_the_budget() {
    let mut s = stream();
    s.set_limits(Limits {
        max_working_bytes: 0,
        ..s.limits()
    })
    .unwrap();
    assert_eq!(
        s.add_surface(surface(0)),
        Err(SurfaceError::Limit(LimitError::WorkingBytes))
    );
    assert_eq!(s.working_bytes(), 0);
    s.set_limits(Limits::default()).unwrap();
    let id = s.add_surface(surface(0)).unwrap();
    let slots = s.working_bytes();
    let frame = FrameView::new(
        FrameLayout {
            width: 1,
            height: 2,
            stride: 4,
            format: PixelFormat::Indexed8,
        },
        &[0, 255, 255, 255, 1],
        Some(&[[0; 4], [1; 4]]),
    )
    .unwrap();
    s.set_limits(Limits {
        max_working_bytes: slots + 9,
        ..s.limits()
    })
    .unwrap();
    assert_eq!(
        s.submit(id, frame, Damage::Full, Reject),
        Err(PresentError::Limit(LimitError::WorkingBytes))
    );
    s.set_limits(Limits {
        max_working_bytes: slots + 10,
        ..s.limits()
    })
    .unwrap();
    s.present(id, frame, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    assert_eq!(s.working_bytes(), slots + 10);
    assert!(s.present(id, frame, Damage::Auto).unwrap().is_none());
    let budget = slots + 20 + size_of::<PixelRect>();
    s.set_limits(Limits {
        max_working_bytes: budget - 1,
        ..s.limits()
    })
    .unwrap();
    let damage = Damage::Rectangles(&[FIRST]);
    assert_eq!(
        s.submit(id, frame, damage, Reject),
        Err(PresentError::Limit(LimitError::WorkingBytes))
    );
    s.set_limits(Limits {
        max_working_bytes: budget,
        ..s.limits()
    })
    .unwrap();
    assert_eq!(
        s.submit(id, frame, damage, Reject),
        Ok(SubmitOutcome::Queued)
    );
    assert_eq!(s.working_bytes(), budget);
    assert_eq!(
        s.set_limits(Limits {
            max_damage_rectangles: 0,
            ..s.limits()
        }),
        Err(LimitError::DamageRectangles)
    );
    s.next_presentation().unwrap().unwrap().commit();
    assert_eq!(s.working_bytes(), slots + 10);
}

#[test]
fn stalled_output_and_replacement_are_charged_across_surfaces() {
    let mut s = stream();
    let a = s.add_surface(surface(0)).unwrap();
    let b = s.add_surface(surface(1)).unwrap();
    let slots = s.working_bytes();
    s.set_limits(Limits {
        max_working_bytes: slots + 12,
        ..s.limits()
    })
    .unwrap();
    let frame = gray(&[1, 2]);
    let mut oversized = Vec::with_capacity(64);
    oversized.push(1);
    let update = s.present(a, frame, Damage::Full).unwrap().unwrap();
    assert_eq!(update.output_budget(), 10);
    assert_eq!(
        update.queue_output(oversized),
        Err(LimitError::WorkingBytes)
    );
    let mut encoded = Vec::with_capacity(8);
    encoded.extend([7, 8, 9]);
    s.present(a, frame, Damage::Full)
        .unwrap()
        .unwrap()
        .queue_output(encoded)
        .unwrap();
    s.advance(2).unwrap();
    assert_eq!(s.working_bytes(), slots + 10);
    assert_eq!(
        s.submit(b, frame, Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Queued)
    );
    assert_eq!(s.working_bytes(), slots + 12);
    for damage in [Damage::Auto, Damage::Rectangles(&[FIRST])] {
        assert_eq!(
            s.submit(b, gray(&[9, 9, 9]), damage, KeepLatest),
            Err(PresentError::Limit(LimitError::WorkingBytes))
        );
    }
    assert_eq!(s.waiting_count(), 1);
    assert_eq!(s.pending_bytes(), [9]);
    s.advance(1).unwrap();
    assert_eq!(s.working_bytes(), slots + 4);
    let retained = s.next_presentation().unwrap().unwrap();
    assert!(retained.frame().rows().eq(frame.rows()));
}

#[test]
fn counts_bytes_immediately_and_updates_only_on_completion() {
    let mut s = stream();
    let id = s.add_surface(surface(0)).unwrap();
    let frame = gray(&[1, 2, 3]);
    s.present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .queue_output_with_commands(vec![0; 5], 3)
        .unwrap();
    s.advance(2).unwrap();
    assert!(s.advance(4).is_err());
    let mut sink = &mut [0_u8; 0][..];
    assert_eq!(
        s.write_to(&mut sink).unwrap_err().kind(),
        std::io::ErrorKind::WriteZero
    );
    assert_eq!(
        s.statistics(),
        Statistics {
            submitted: 1,
            bytes_encoded: 5,
            bytes_written: 2,
            queued_bytes: 3,
            peak_queued_bytes: 5,
            commands: 3,
            ..Statistics::default()
        }
    );
    s.write_to(&mut Vec::new()).unwrap();
    assert!(s.present(id, frame, Damage::Auto).unwrap().is_none());
    let changed = gray(&[1, 9, 3]);
    s.present(id, changed, Damage::Auto)
        .unwrap()
        .unwrap()
        .queue_output(vec![1; 2])
        .unwrap();
    assert_eq!(s.statistics().transmitted, 1);
    s.advance(2).unwrap();
    s.present(id, frame, Damage::Rectangles(&[FIRST]))
        .unwrap()
        .unwrap()
        .commit();
    assert_eq!(
        s.statistics(),
        Statistics {
            submitted: 4,
            transmitted: 3,
            unchanged: 1,
            dropped: 0,
            full_updates: 1,
            partial_updates: 2,
            pixels_examined: 6,
            pixels_updated: 5,
            commands: 4,
            bytes_encoded: 7,
            bytes_written: 7,
            queued_bytes: 0,
            peak_queued_bytes: 5,
        }
    );
}

#[test]
fn accounts_for_replacement_cancellation_and_abandoned_presentations() {
    let mut s = stream();
    let id = s.add_surface(surface(0)).unwrap();
    let current = gray(&[1, 2]);
    let changed = gray(&[2, 2]);
    s.present(id, current, Damage::Full)
        .unwrap()
        .unwrap()
        .queue_output(vec![5])
        .unwrap();
    assert_eq!(
        s.submit(id, changed, Damage::Auto, Reject),
        Err(PresentError::OutputPending)
    );
    assert_eq!(
        s.submit(id, changed, Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Queued)
    );
    assert_eq!(s.statistics().dropped, 0);
    assert_eq!(
        s.submit(id, changed, Damage::Full, KeepLatest),
        Ok(SubmitOutcome::Replaced)
    );
    assert_eq!(
        s.submit(id, changed, Damage::Auto, DropNewest),
        Ok(SubmitOutcome::Dropped)
    );
    assert_eq!(s.statistics().dropped, 2);
    assert_eq!(
        s.submit(id, current, Damage::Auto, KeepLatest),
        Ok(SubmitOutcome::Unchanged)
    );
    assert_eq!(s.statistics().dropped, 3);
    s.advance(1).unwrap();
    drop(s.present(id, changed, Damage::Full).unwrap().unwrap());
    let stats = s.statistics();
    assert_eq!(
        (
            stats.submitted,
            stats.transmitted,
            stats.unchanged,
            stats.dropped
        ),
        (6, 1, 1, 4)
    );
}

#[test]
fn zero_damage_budget_preserves_changes_through_full_updates() {
    let mut s = stream();
    let id = s.add_surface(surface(0)).unwrap();
    s.set_limits(Limits {
        max_damage_rectangles: 0,
        max_output_bytes: 0,
        ..s.limits()
    })
    .unwrap();
    for pixel in [1, 2] {
        let update = s
            .present(id, gray(&[pixel]), Damage::Auto)
            .unwrap()
            .unwrap();
        assert_eq!(update.damage(), Damage::Full);
        update.queue_output(Vec::new()).unwrap();
    }
    assert_eq!(s.statistics().full_updates, 2);
    assert_eq!(s.statistics().commands, 0);
}
