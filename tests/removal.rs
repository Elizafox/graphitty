//! Surface removal through the public presentation and transport APIs.

use graphitty::{
    Backpressure, CellRect, Damage, FrameLayout, FrameView, LimitError, Limits, PixelFormat,
    PresentError, Scale, Surface, SurfaceError, SurfaceId, SurfaceStream,
};
use std::io::ErrorKind;

mod support;
use support::Writer;

fn surface(column: usize) -> Surface {
    Surface::new(
        CellRect {
            column,
            row: 1,
            columns: 3,
            rows: 1,
        },
        Scale::Stretch,
    )
}

fn frame() -> FrameView<'static> {
    FrameView::new(
        FrameLayout {
            width: 1,
            height: 2,
            stride: 1,
            format: PixelFormat::Gray8,
        },
        &[255, 0],
        None,
    )
    .unwrap()
}

fn encode(stream: &mut SurfaceStream, id: SurfaceId) {
    stream
        .present(id, frame(), Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
}

fn encode_next(stream: &mut SurfaceStream, id: SurfaceId) {
    let update = stream.next_presentation().unwrap().unwrap();
    assert_eq!(update.surface(), id);
    update.encode().unwrap();
}

const LEFT: &[u8] = b"\x1b[0m\x1b[2;2H\x1b[3X";
const RIGHT: &[u8] = b"\x1b[0m\x1b[2;7H\x1b[3X";

fn moving_pair() -> (SurfaceStream, SurfaceId, SurfaceId) {
    let mut stream = SurfaceStream::half_blocks().unwrap();
    let moving = stream.add_surface(surface(1)).unwrap();
    let other = stream.add_surface(surface(11)).unwrap();
    for id in [moving, other] {
        encode(&mut stream, id);
        stream.write_to(&mut std::io::sink()).unwrap();
    }
    stream.reconfigure_surface(moving, surface(6)).unwrap();
    encode_next(&mut stream, moving);
    (stream, moving, other)
}

#[test]
fn a_neighbour_can_move_into_vacated_cells_while_removal_is_stalled() {
    let changed = FrameView::new(frame().layout(), &[0, 255], None).unwrap();
    let (mut reference, moving, other) = moving_pair();
    let mut expected = Vec::new();
    reference.write_to(&mut expected).unwrap();
    let move_len = expected.len();
    reference.remove_surface(moving).unwrap();
    reference.write_to(&mut expected).unwrap();
    reference.reconfigure_surface(other, surface(1)).unwrap();
    reference
        .submit(other, changed, Damage::Full, Backpressure::KeepLatest)
        .unwrap();
    encode_next(&mut reference, other);
    reference.write_to(&mut expected).unwrap();

    for split in 1..move_len {
        let (mut stream, moving, other) = moving_pair();
        let mut writer = Writer {
            steps: [
                Ok(split),
                Err(ErrorKind::WouldBlock.into()),
                Ok(move_len - split),
                Ok(RIGHT.len() - 1),
                Err(ErrorKind::WouldBlock.into()),
            ]
            .into(),
            ..Writer::default()
        };
        assert_eq!(
            stream.write_to(&mut writer).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        for (id, image) in [(moving, frame()), (other, changed)] {
            stream
                .submit(id, image, Damage::Full, Backpressure::KeepLatest)
                .unwrap();
        }
        stream.remove_surface(moving).unwrap();
        assert_eq!(stream.waiting_count(), 1);
        assert_eq!(
            stream.statistics().queued_bytes,
            move_len - split + RIGHT.len()
        );
        assert_eq!(
            stream.reconfigure_surface(other, surface(1)),
            Err(SurfaceError::Overlap(moving))
        );

        assert_eq!(
            stream.write_to(&mut writer).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(stream.statistics().queued_bytes, 1);
        assert_eq!(
            stream.reconfigure_surface(other, surface(6)),
            Err(SurfaceError::Overlap(moving))
        );
        stream.reconfigure_surface(other, surface(1)).unwrap();
        stream.write_to(&mut writer).unwrap();
        encode_next(&mut stream, other);
        stream.write_to(&mut writer).unwrap();
        assert_eq!(writer.received, expected, "split at byte {split}");
        assert_eq!(stream.surface(other), Ok(&surface(1)));
        assert!(
            stream
                .present(other, changed, Damage::Auto)
                .unwrap()
                .is_none()
        );
        assert_eq!(stream.statistics().dropped, 1);
        assert_eq!(stream.statistics().transmitted, 4);
        assert_eq!(stream.working_bytes(), reference.working_bytes());
    }
}

#[test]
fn first_transfer_needs_cleanup_only_after_the_first_byte() {
    for started in [false, true] {
        let mut stream = SurfaceStream::half_blocks().unwrap();
        let id = stream.add_surface(surface(1)).unwrap();
        let slots = stream.working_bytes();
        encode(&mut stream, id);
        let draw = stream.pending_bytes().to_vec();
        let mut bytes = Vec::new();
        if started {
            bytes.push(draw[0]);
            stream.advance(1).unwrap();
        }
        assert_eq!(
            stream.removal_cells(id),
            Ok(started.then_some(surface(1).cells))
        );
        stream.remove_surface(id).unwrap();
        assert_eq!(stream.surface(id), Err(SurfaceError::UnknownSurface));
        assert_eq!(stream.remove_surface(id), Err(SurfaceError::UnknownSurface));
        stream.write_to(&mut bytes).unwrap();
        if started {
            assert_eq!(bytes, [draw.as_slice(), LEFT].concat());
        } else {
            assert_eq!(bytes, b"");
        }
        assert_eq!(stream.statistics().transmitted, u64::from(started));
        assert_eq!(stream.statistics().dropped, u64::from(!started));
        assert_eq!(stream.working_bytes(), slots);
    }
}

#[test]
fn removal_cancels_waiting_moves_and_clears_only_the_last_visible_destination() {
    for started in [false, true] {
        let mut stream = SurfaceStream::half_blocks().unwrap();
        let id = stream.add_surface(surface(1)).unwrap();
        encode(&mut stream, id);
        stream.write_to(&mut std::io::sink()).unwrap();
        stream.reconfigure_surface(id, surface(6)).unwrap();
        encode_next(&mut stream, id);
        if started {
            stream.advance(1).unwrap();
        }
        let suffix = stream.pending_bytes().to_vec();
        stream.reconfigure_surface(id, surface(11)).unwrap();
        let visible = if started { surface(6) } else { surface(1) };
        let clear = if started { RIGHT } else { LEFT };
        assert_eq!(stream.removal_cells(id), Ok(Some(visible.cells)));
        stream.remove_surface(id).unwrap();
        assert_eq!(stream.waiting_count(), 0);
        assert_eq!(
            stream.invalidate_surface(id),
            Err(SurfaceError::UnknownSurface)
        );
        assert_eq!(
            stream.next_presentation().unwrap_err(),
            PresentError::OutputPending
        );
        stream.add_surface(surface(11)).unwrap();
        if started {
            assert_eq!(stream.pending_bytes(), suffix);
            stream.advance(suffix.len()).unwrap();
        }
        assert_eq!(stream.pending_bytes(), clear);
        stream.advance(clear.len() - 1).unwrap();
        assert_eq!(stream.add_surface(visible), Err(SurfaceError::Overlap(id)));
        stream.advance(1).unwrap();
        assert_ne!(stream.add_surface(visible).unwrap(), id);
        assert_eq!(stream.statistics().transmitted, if started { 2 } else { 1 });
    }
}

#[test]
fn removals_follow_the_current_frame_and_precede_waiting_frames() {
    let mut stream = SurfaceStream::half_blocks().unwrap();
    let left = stream.add_surface(surface(1)).unwrap();
    let right = stream.add_surface(surface(6)).unwrap();
    let other = stream.add_surface(surface(11)).unwrap();
    for id in [left, right] {
        encode(&mut stream, id);
        stream.write_to(&mut std::io::sink()).unwrap();
    }
    encode(&mut stream, other);
    let draw = stream.pending_bytes().to_vec();
    stream.remove_surface(right).unwrap();
    stream.remove_surface(left).unwrap();
    stream
        .submit(other, frame(), Damage::Full, Backpressure::KeepLatest)
        .unwrap();
    let expected = [draw.as_slice(), RIGHT, LEFT].concat();
    assert_eq!(stream.statistics().queued_bytes, expected.len());
    assert_eq!(stream.statistics().peak_queued_bytes, expected.len());
    let mut bytes = Vec::new();
    stream.write_to(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
    assert_eq!(stream.statistics().transmitted, 3);
    assert_eq!(stream.statistics().queued_bytes, 0);
    assert_eq!(
        stream.next_presentation().unwrap().unwrap().surface(),
        other
    );
}

#[test]
fn a_failed_cleanup_does_not_cancel_the_waiting_frame() {
    let mut stream = SurfaceStream::half_blocks().unwrap();
    let id = stream.add_surface(surface(1)).unwrap();
    encode(&mut stream, id);
    stream.write_to(&mut std::io::sink()).unwrap();
    stream.reconfigure_surface(id, surface(6)).unwrap();
    let stats = stream.statistics();
    stream
        .set_limits(Limits {
            max_output_bytes: LEFT.len() - 1,
            ..stream.limits()
        })
        .unwrap();
    assert_eq!(
        stream.remove_surface(id),
        Err(SurfaceError::Limit(LimitError::OutputBytes))
    );
    assert_eq!(stream.statistics(), stats);
    assert_eq!(stream.waiting_count(), 1);
    assert_eq!(
        stream.add_surface(surface(6)),
        Err(SurfaceError::Overlap(id))
    );
    stream.set_limits(Limits::default()).unwrap();
    stream.remove_surface(id).unwrap();
    assert_eq!(stream.pending_bytes(), LEFT);
    assert_eq!(stream.waiting_count(), 0);
}

#[test]
fn draining_one_removal_frees_the_budget_for_the_next() {
    let mut stream = SurfaceStream::half_blocks().unwrap();
    let left = stream.add_surface(surface(1)).unwrap();
    let right = stream.add_surface(surface(6)).unwrap();
    let slots = stream.working_bytes();
    for id in [left, right] {
        encode(&mut stream, id);
        stream.write_to(&mut std::io::sink()).unwrap();
    }
    let limits = Limits {
        max_surfaces: 2,
        max_working_bytes: stream.working_bytes() + LEFT.len(),
        ..stream.limits()
    };
    stream.set_limits(limits).unwrap();
    stream.remove_surface(left).unwrap();
    stream.advance(LEFT.len() - 1).unwrap();
    let pending = stream.statistics();
    assert_eq!(pending.queued_bytes, 1);
    assert_eq!(stream.working_bytes(), limits.max_working_bytes);
    assert_eq!(
        stream.remove_surface(right),
        Err(SurfaceError::Limit(LimitError::WorkingBytes))
    );
    assert_eq!(
        stream.add_surface(surface(11)),
        Err(SurfaceError::Limit(LimitError::Surfaces))
    );
    assert_eq!(
        stream.set_limits(Limits {
            max_output_bytes: LEFT.len() - 1,
            ..limits
        }),
        Err(LimitError::OutputBytes)
    );
    assert_eq!(stream.limits(), limits);
    assert_eq!(stream.statistics(), pending);
    assert_eq!(stream.pending_bytes(), b"X");
    assert_eq!(stream.removal_cells(right), Ok(Some(surface(6).cells)));

    stream.advance(1).unwrap();
    stream.remove_surface(right).unwrap();
    assert_eq!(stream.pending_bytes(), RIGHT);
    let replacement = stream.add_surface(surface(1)).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    assert_eq!(stream.working_bytes(), slots);
    assert_eq!(stream.surface(replacement), Ok(&surface(1)));
    let done = stream.statistics();
    assert_eq!(done.queued_bytes, 0);
    assert_eq!(done.bytes_written, done.bytes_encoded);
    assert_eq!(done.transmitted, 2);
    assert_eq!(done.dropped, 0);
}
