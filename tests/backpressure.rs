//! Backpressure across short writes, replacements and independent surfaces.

use graphitty::{
    Backpressure::{DropNewest, KeepLatest, Reject},
    CellRect, Confinement, Damage, FrameLayout, FrameView, Limits, PixelFormat, PixelRect,
    PresentError, Scale, Statistics,
    SubmitOutcome::{Dropped, Queued, Replaced, Unchanged},
    Surface, SurfaceError, SurfaceId, SurfaceStream,
};
use std::io::ErrorKind;

mod support;
use support::Writer;

fn setup() -> (SurfaceStream, SurfaceId, SurfaceId) {
    let mut stream = SurfaceStream::new(None, Confinement::Strict).unwrap();
    let mut add = |column| {
        let cells = CellRect {
            column,
            row: 0,
            columns: 1,
            rows: 1,
        };
        stream
            .add_surface(Surface::new(cells, Scale::Stretch))
            .unwrap()
    };
    let first = add(0);
    let second = add(1);
    (stream, first, second)
}

fn frame(bytes: &[u8]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width: bytes.len(),
            height: 1,
            stride: bytes.len(),
            format: PixelFormat::Gray8,
        },
        bytes,
        None,
    )
    .unwrap()
}

fn rect(x: usize, width: usize) -> PixelRect {
    PixelRect {
        x,
        y: 0,
        width,
        height: 1,
    }
}

fn start(stream: &mut SurfaceStream, id: SurfaceId, bytes: &[u8]) {
    let update = stream
        .present(id, frame(bytes), Damage::Full)
        .unwrap()
        .unwrap();
    update.queue_output(bytes.to_vec()).unwrap();
    stream.advance(1).unwrap();
}

#[test]
fn removing_an_undrawn_surface_cancels_only_its_own_work() {
    let (mut stream, a, b) = setup();
    let slots = stream.working_bytes();
    let cells = *stream.surface(a).unwrap();
    stream
        .present(a, frame(&[1]), Damage::Full)
        .unwrap()
        .unwrap()
        .queue_output(vec![1, 2])
        .unwrap();
    for id in [a, b] {
        stream
            .submit(id, frame(&[3]), Damage::Auto, KeepLatest)
            .unwrap();
    }

    stream.remove_surface(a).unwrap();
    assert_eq!(stream.pending_bytes(), b"");
    assert_eq!(stream.waiting_count(), 1);
    assert_eq!(stream.working_bytes(), slots + 1);
    assert_eq!(stream.statistics().dropped, 2);

    let replacement = stream.add_surface(cells).unwrap();
    assert_eq!(
        stream.submit(a, frame(&[4]), Damage::Full, KeepLatest),
        Err(PresentError::Surface(SurfaceError::UnknownSurface))
    );
    stream
        .submit(replacement, frame(&[4]), Damage::Full, KeepLatest)
        .unwrap();
    for (id, pixel) in [(b, 3), (replacement, 4)] {
        let update = stream.next_presentation().unwrap().unwrap();
        assert_eq!(update.surface(), id);
        assert_eq!(update.frame().rows().next(), Some(&[pixel][..]));
        update.commit();
    }
    assert_eq!(stream.waiting_count(), 0);
}

#[test]
fn removal_preserves_started_transfers_and_committed_images() {
    let (mut stream, a, b) = setup();
    start(&mut stream, b, &[1, 2, 3]);
    stream
        .submit(b, frame(&[4]), Damage::Full, KeepLatest)
        .unwrap();
    stream.remove_surface(a).unwrap();
    assert_eq!(stream.remove_surface(b), Err(SurfaceError::CleanupRequired));
    assert_eq!(stream.pending_bytes(), [2, 3]);
    stream.advance(2).unwrap();
    assert_eq!(stream.remove_surface(b), Err(SurfaceError::CleanupRequired));
    assert_eq!(stream.waiting_count(), 1);
    let next = stream.next_presentation().unwrap().unwrap();
    assert_eq!(next.surface(), b);
    next.commit();
    assert_eq!(stream.remove_surface(b), Err(SurfaceError::CleanupRequired));
    assert!(
        stream
            .present(b, frame(&[4]), Damage::Auto)
            .unwrap()
            .is_none()
    );
    assert_eq!(stream.statistics().dropped, 0);
}

#[test]
fn rejection_and_dropping_have_distinct_outcomes() {
    let (mut stream, a, b) = setup();
    start(&mut stream, a, &[1, 2, 3]);
    let incoming = frame(&[4, 5, 6]);
    assert_eq!(
        stream.submit(b, incoming, Damage::Full, Reject),
        Err(PresentError::OutputPending)
    );
    assert_eq!(
        stream.submit(a, incoming, Damage::Auto, DropNewest),
        Ok(Dropped)
    );
    assert_eq!(stream.waiting_count(), 0);
    assert_eq!(stream.pending_bytes(), [2, 3]);
    assert_eq!(
        stream.next_presentation().unwrap_err(),
        PresentError::OutputPending
    );
    stream.advance(2).unwrap();
    assert!(stream.next_presentation().unwrap().is_none());
    assert_eq!(stream.submit(a, incoming, Damage::Auto, Reject), Ok(Queued));
    assert_eq!(
        stream.present(b, incoming, Damage::Full).unwrap_err(),
        PresentError::OutputPending
    );
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(0, 3)]));
    update.commit();
    assert!(stream.present(a, incoming, Damage::Auto).unwrap().is_none());
}

#[test]
fn automatic_replacement_compares_with_the_transfer_that_will_commit() {
    let (mut stream, a, _) = setup();
    let old = frame(&[0, 0, 0]);
    stream
        .present(a, old, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    start(&mut stream, a, &[1, 0, 0]);
    let next = frame(&[1, 0, 2]);
    assert_eq!(stream.submit(a, next, Damage::Auto, KeepLatest), Ok(Queued));
    assert_eq!(
        stream.submit(a, next, Damage::Auto, KeepLatest),
        Ok(Replaced)
    );
    assert_eq!(
        stream.submit(a, frame(&[1, 0, 0]), Damage::Auto, KeepLatest),
        Ok(Unchanged)
    );
    assert_eq!(stream.waiting_count(), 0);
    assert_eq!(stream.submit(a, next, Damage::Auto, KeepLatest), Ok(Queued));
    assert_eq!(
        stream.submit(a, old, Damage::Auto, KeepLatest),
        Ok(Replaced)
    );
    stream.advance(2).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(0, 1)]));
    assert!(update.frame().rows().eq(old.rows()));
    update.commit();
    assert!(stream.present(a, old, Damage::Auto).unwrap().is_none());
}

#[test]
fn replacements_accumulate_only_the_requested_pixels() {
    let (mut stream, a, _) = setup();
    start(&mut stream, a, &[1, 2, 3, 4]);
    for (x, value, expected) in [(0, 9, Queued), (3, 8, Replaced), (0, 7, Replaced)] {
        let pixels = [value; 4];
        assert_eq!(
            stream.submit(
                a,
                frame(&pixels),
                Damage::Rectangles(&[rect(x, 1)]),
                KeepLatest
            ),
            Ok(expected)
        );
        assert_eq!(stream.pending_bytes(), [2, 3, 4]);
        assert_eq!(stream.waiting_count(), 1);
    }
    stream.advance(3).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(0, 4)]));
    let final_frame = frame(&[7, 2, 3, 8]);
    assert!(update.frame().rows().eq(final_frame.rows()));
    update.queue_output(vec![7, 2, 3, 8]).unwrap();
    stream.advance(4).unwrap();
    assert!(
        stream
            .present(a, final_frame, Damage::Auto)
            .unwrap()
            .is_none()
    );
}

#[test]
fn drop_newest_keeps_older_work_and_recovers_missed_damage_per_surface() {
    let (mut stream, a, b) = setup();
    let original = frame(&[0, 0, 0]);
    stream
        .present(b, original, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    start(&mut stream, a, &[1, 2, 3]);
    assert_eq!(
        stream.submit(b, frame(&[0, 1, 0]), Damage::Auto, KeepLatest),
        Ok(Queued)
    );
    assert_eq!(
        stream.submit(
            b,
            frame(&[7, 1, 0]),
            Damage::Rectangles(&[rect(0, 1)]),
            DropNewest
        ),
        Ok(Dropped)
    );
    stream.advance(2).unwrap();
    let preserved = stream.next_presentation().unwrap().unwrap();
    assert!(preserved.frame().rows().eq(frame(&[0, 1, 0]).rows()));
    preserved.commit();
    let patch = Damage::Rectangles(&[rect(2, 1)]);
    let other = stream
        .present(a, frame(&[8, 8, 8]), patch)
        .unwrap()
        .unwrap();
    assert!(other.frame().rows().eq(frame(&[1, 2, 8]).rows()));
    other.commit();
    let latest = frame(&[6, 1, 9]);
    let recovered = stream.present(b, latest, patch).unwrap().unwrap();
    assert_eq!(recovered.damage(), Damage::Rectangles(&[rect(0, 3)]));
    assert!(recovered.frame().rows().eq(latest.rows()));
    recovered.commit();
    let partial = stream.present(b, original, patch).unwrap().unwrap();
    assert!(partial.frame().rows().eq(frame(&[6, 1, 0]).rows()));
}

#[test]
fn stalled_stream_keeps_one_image_per_surface_in_original_order() {
    let (mut stream, a, b) = setup();
    stream
        .present(a, frame(&[1, 2, 3]), Damage::Full)
        .unwrap()
        .unwrap()
        .queue_output(vec![1, 2, 3])
        .unwrap();
    let mut writer = Writer {
        steps: [Ok(1), Err(ErrorKind::WouldBlock.into())].into(),
        ..Writer::default()
    };
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert_eq!(
        stream.submit(b, frame(&[4, 5, 6]), Damage::Full, KeepLatest),
        Ok(Queued)
    );
    assert_eq!(
        stream.submit(a, frame(&[7, 8, 9]), Damage::Auto, KeepLatest),
        Ok(Queued)
    );
    // Only the three bytes for B's replacement may coexist with the
    // active transfer and the two waiting images.
    let retained = stream.working_bytes();
    stream
        .set_limits(Limits {
            max_working_bytes: retained + 3,
            ..stream.limits()
        })
        .unwrap();
    for n in (0..=255).cycle().take(4096) {
        let bytes = [n, 5, 6];
        assert_eq!(
            stream.submit(b, frame(&bytes), Damage::Auto, KeepLatest),
            Ok(Replaced)
        );
        writer.steps.push_back(Err(ErrorKind::WouldBlock.into()));
        assert_eq!(
            stream.write_to(&mut writer).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(stream.working_bytes(), retained);
        assert_eq!(stream.waiting_count(), 2);
        assert_eq!(stream.pending_bytes(), [2, 3]);
    }
    let stalled = stream.statistics();
    assert_eq!(stalled.dropped, 4096);
    assert_eq!(stalled.transmitted, 0);
    assert_eq!(stalled.bytes_written, 1);
    assert_eq!(stalled.queued_bytes, 2);
    assert_eq!(writer.received, [1]);
    stream.write_to(&mut writer).unwrap();
    for id in [b, a] {
        let update = stream.next_presentation().unwrap().unwrap();
        assert_eq!(update.surface(), id);
        let bytes = update.frame().rows().next().unwrap().to_vec();
        assert!(
            bytes.capacity() <= update.output_budget(),
            "capacity {}, budget {}",
            bytes.capacity(),
            update.output_budget()
        );
        update.queue_output(bytes).unwrap();
        stream.write_to(&mut writer).unwrap();
    }
    assert_eq!(writer.received, [1, 2, 3, 255, 5, 6, 7, 8, 9]);
    assert_eq!(stream.waiting_count(), 0);
    assert!(stream.next_presentation().unwrap().is_none());
}

#[test]
fn invalid_submissions_do_not_corrupt_waiting_work() {
    let (mut stream, a, _) = setup();
    let pixels = frame(&[1, 2, 3]);
    assert_eq!(
        stream.submit(a, pixels, Damage::Auto, DropNewest),
        Ok(Queued)
    );
    for policy in [KeepLatest, DropNewest] {
        assert_eq!(
            stream.submit(a, pixels, Damage::Rectangles(&[rect(3, 1)]), policy),
            Err(PresentError::InvalidRectangle(0))
        );
    }
    let update = stream.next_presentation().unwrap().unwrap();
    assert!(update.frame().rows().eq(pixels.rows()));
    update.commit();
    assert!(
        stream
            .present(a, pixels, Damage::Rectangles(&[]))
            .unwrap()
            .is_none()
    );
}

#[test]
fn recovery_includes_missed_pixels_and_unchanged_forced_regions() {
    let (mut stream, a, _) = setup();
    start(&mut stream, a, &[1, 2, 3, 4]);
    assert_eq!(
        stream.submit(
            a,
            frame(&[1, 9, 3, 4]),
            Damage::Rectangles(&[rect(1, 1)]),
            DropNewest
        ),
        Ok(Dropped)
    );
    assert_eq!(
        stream.submit(
            a,
            frame(&[1, 8, 3, 4]),
            Damage::Rectangles(&[rect(2, 1)]),
            KeepLatest
        ),
        Ok(Queued)
    );
    stream.advance(3).unwrap();
    let recovered = stream.next_presentation().unwrap().unwrap();
    assert_eq!(recovered.damage(), Damage::Rectangles(&[rect(1, 2)]));
    assert!(recovered.frame().rows().eq(frame(&[1, 8, 3, 4]).rows()));
}

#[test]
fn empty_damage_preserves_waiting_work_unless_the_layout_changes() {
    let (mut stream, a, _) = setup();
    let first = frame(&[1, 2, 3]);
    assert_eq!(
        stream.submit(a, first, Damage::Full, KeepLatest),
        Ok(Queued)
    );
    assert_eq!(
        stream.submit(a, frame(&[9; 3]), Damage::Rectangles(&[]), KeepLatest),
        Ok(Unchanged)
    );
    let update = stream.next_presentation().unwrap().unwrap();
    assert!(update.frame().rows().eq(first.rows()));
    update.commit();

    assert_eq!(
        stream.submit(a, first, Damage::Full, KeepLatest),
        Ok(Queued)
    );
    let resized = frame(&[4, 5]);
    assert_eq!(
        stream.submit(a, resized, Damage::Rectangles(&[]), KeepLatest),
        Ok(Replaced)
    );
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Full);
    assert!(update.frame().rows().eq(resized.rows()));
}

// Each test record is a three-pixel row between two framing bytes.
const INITIAL_RECORD: &[u8] = b"<abc>";

fn write_prefix(stream: &mut SurfaceStream, writer: &mut Writer, split: usize) {
    let length = stream.pending_bytes().len();
    if split == length {
        stream.write_to(writer).unwrap();
        return;
    }
    if split > 0 {
        writer.steps.push_back(Ok(split));
    }
    writer.steps.push_back(Err(ErrorKind::WouldBlock.into()));
    assert_eq!(
        stream.write_to(writer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert_eq!(stream.pending_bytes().len(), length.strict_sub(split));
}

fn replace_during_transfer(first: usize, second: usize) -> (Vec<u8>, Statistics) {
    let (mut stream, id, _) = setup();
    let mut writer = Writer::default();
    stream
        .present(id, frame(b"abc"), Damage::Full)
        .unwrap()
        .unwrap()
        .queue_output(INITIAL_RECORD.to_vec())
        .unwrap();
    write_prefix(&mut stream, &mut writer, first);

    // Bytes outside the patches are deliberately different from the baseline.
    for (source, x, outcome) in [(b"x..", 0, Queued), (b"..z", 2, Replaced)] {
        assert_eq!(
            stream.submit(
                id,
                frame(source),
                Damage::Rectangles(&[rect(x, 1)]),
                KeepLatest
            ),
            Ok(outcome)
        );
    }
    stream.write_to(&mut writer).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    let row = update.frame().rows().next().unwrap();
    let encoded = [b"<".as_slice(), row, b">"].concat();
    update.queue_output(encoded).unwrap();
    write_prefix(&mut stream, &mut writer, second);
    stream.write_to(&mut writer).unwrap();
    assert!(
        stream
            .present(id, frame(b"xbz"), Damage::Auto)
            .unwrap()
            .is_none()
    );
    (writer.received, stream.statistics())
}

#[test]
fn every_split_before_and_after_replacement_matches_uninterrupted_output() {
    let length = INITIAL_RECORD.len();
    let reference = replace_during_transfer(length, length);
    assert_eq!(reference.0, b"<abc><xbz>");
    assert_eq!(reference.1.transmitted, 2);
    assert_eq!(reference.1.dropped, 1);
    for first in 0..=length {
        for second in 0..=length {
            assert_eq!(
                replace_during_transfer(first, second),
                reference,
                "split positions {first} and {second}"
            );
        }
    }
}

#[test]
fn invalidation_during_a_short_write_reaches_waiting_work_and_survives_replacement() {
    let (mut stream, a, _) = setup();
    let original = frame(&[1, 2, 3, 4]);
    start(&mut stream, a, &[1, 2, 3, 4]);
    assert_eq!(
        stream.submit(a, frame(&[9, 2, 3, 4]), Damage::Auto, KeepLatest),
        Ok(Queued)
    );
    stream.invalidate_region(a, rect(3, 1)).unwrap();
    assert_eq!(stream.pending_bytes(), &[2, 3, 4]);
    stream.advance(3).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(
        update.damage(),
        Damage::Rectangles(&[rect(0, 1), rect(3, 1)])
    );
    update.queue_output(vec![8, 9]).unwrap();
    stream.advance(1).unwrap();
    // Even the same region must be repaired again if damaged mid-transfer.
    stream.invalidate_region(a, rect(3, 1)).unwrap();
    assert_eq!(
        stream.submit(a, original, Damage::Auto, KeepLatest),
        Ok(Queued)
    );
    let latest = frame(&[9, 2, 3, 4]);
    assert_eq!(
        stream.submit(a, latest, Damage::Auto, KeepLatest),
        Ok(Replaced)
    );
    stream.advance(1).unwrap();
    let repair = stream.next_presentation().unwrap().unwrap();
    assert_eq!(repair.damage(), Damage::Rectangles(&[rect(3, 1)]));
    repair.commit();
    assert!(stream.present(a, latest, Damage::Auto).unwrap().is_none());
}

#[test]
fn surface_and_global_repaints_keep_explicit_source_edits_isolated() {
    let (mut stream, a, b) = setup();
    let original = frame(&[1, 2, 3, 4]);
    for id in [a, b] {
        stream
            .present(id, original, Damage::Auto)
            .unwrap()
            .unwrap()
            .commit();
    }
    stream.invalidate_surface(a).unwrap();
    assert!(stream.present(b, original, Damage::Auto).unwrap().is_none());
    let edited = frame(&[9, 9, 9, 9]);
    let update = stream
        .present(a, edited, Damage::Rectangles(&[rect(2, 1)]))
        .unwrap()
        .unwrap();
    assert_eq!(update.damage(), Damage::Full);
    assert_eq!(update.frame().rows().next(), Some(&[1, 2, 9, 4][..]));
    update.commit();
    stream.invalidate_all();
    for id in [b, a] {
        let update = stream
            .present(id, edited, Damage::Rectangles(&[]))
            .unwrap()
            .unwrap();
        assert_eq!(update.damage(), Damage::Full);
        update.commit();
        assert!(
            stream
                .present(id, edited, Damage::Rectangles(&[]))
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn invalid_regions_and_abandoned_updates_do_not_consume_repairs() {
    let (mut stream, a, _) = setup();
    let (_, foreign, _) = setup();
    let pixels = frame(&[1, 2, 3, 4]);
    stream
        .present(a, pixels, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    stream.invalidate_region(a, rect(1, 1)).unwrap();
    stream.invalidate_region(a, rect(2, 1)).unwrap();
    for bad in [rect(0, 0), rect(4, 1), rect(usize::MAX, 2)] {
        assert_eq!(
            stream.invalidate_region(a, bad),
            Err(PresentError::InvalidRectangle(0))
        );
    }
    assert_eq!(
        stream.invalidate_surface(foreign),
        Err(SurfaceError::UnknownSurface)
    );
    assert_eq!(
        stream.invalidate_region(foreign, rect(0, 1)),
        Err(PresentError::Surface(SurfaceError::UnknownSurface))
    );
    {
        let abandoned = stream.present(a, pixels, Damage::Auto).unwrap().unwrap();
        assert_eq!(abandoned.damage(), Damage::Rectangles(&[rect(1, 2)]));
    }
    stream
        .set_limits(Limits {
            max_damage_rectangles: 0,
            ..stream.limits()
        })
        .unwrap();
    let retry = stream.present(a, pixels, Damage::Auto).unwrap().unwrap();
    assert_eq!(retry.damage(), Damage::Full);
    retry.commit();
}

#[test]
fn repairs_share_the_snapshot_and_damage_budget_with_source_changes() {
    let (mut stream, a, _) = setup();
    let pixels = frame(&[1, 2, 3, 4]);
    stream
        .present(a, pixels, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    let used = stream.working_bytes();
    let budget = used + 4 + size_of::<PixelRect>();
    stream
        .set_limits(Limits {
            max_working_bytes: budget,
            ..stream.limits()
        })
        .unwrap();
    assert_eq!(
        stream.submit(
            a,
            frame(&[9, 9, 9, 9]),
            Damage::Rectangles(&[rect(0, 1)]),
            Reject
        ),
        Ok(Queued)
    );
    assert_eq!(stream.working_bytes(), budget);
    stream.invalidate_region(a, rect(3, 1)).unwrap();
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.output_budget(), 0);
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(0, 4)]));
    assert_eq!(update.frame().rows().next(), Some(&[9, 2, 3, 4][..]));
    update.commit();
    assert_eq!(stream.working_bytes(), used);
}
