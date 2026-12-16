//! End-of-stream ownership, framing and retries.
use graphitty::{
    Backend, BackendCapabilities, Backpressure, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, EncodeError, FrameLayout, FrameView, LimitError, Limits, PixelFormat,
    PlacementSupport, Scale, ShutdownError, ShutdownMode, Surface, SurfaceId, SurfaceStream,
};
use std::io::ErrorKind;

mod support;
use support::Writer;

fn stream(cleanup: bool) -> SurfaceStream {
    let reports = Capabilities {
        cell_metrics: Some(CellMetrics {
            width: 1,
            height: 2,
        }),
        half_blocks: Some(BackendCapabilities {
            colour_depth: ColourDepth::Colours16,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    SurfaceStream::with_backend(reports.select(Backend::HalfBlocks, &[]).unwrap()).unwrap()
}

fn add(s: &mut SurfaceStream, column: usize) -> SurfaceId {
    s.add_surface(Surface::new(
        CellRect {
            column,
            row: 1,
            columns: 5,
            rows: 1,
        },
        Scale::Native,
    ))
    .unwrap()
}

fn image(pixels: &[u8; 6]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width: 3,
            height: 2,
            stride: 3,
            format: PixelFormat::Gray8,
        },
        pixels,
        None,
    )
    .unwrap()
}

fn queue(s: &mut SurfaceStream, id: SurfaceId) {
    s.present(id, image(&[255, 255, 255, 0, 0, 0]), Damage::Full)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
}

fn waiting(s: &mut SurfaceStream, id: SurfaceId) {
    s.submit(id, image(&[0; 6]), Damage::Auto, Backpressure::KeepLatest)
        .unwrap();
}

const FIRST: &[u8] = "\x1b[2;2H\x1b[0;97;40m▀▀▀\x1b[0m\x1b[4G".as_bytes();
const SECOND: &[u8] = b"\x1b[2;2H\x1b[0;40m   \x1b[0m\x1b[4G";
const CLEAR: &[u8] = b"\x1b[0m\x1b[2;2H\x1b[3X";

#[test]
fn every_transfer_boundary_preserves_framing_and_mode_semantics() {
    for split in 0..=FIRST.len() {
        for mode in [
            ShutdownMode::Preserve,
            ShutdownMode::Clear,
            ShutdownMode::Detach,
        ] {
            let mut s = stream(true);
            let id = add(&mut s, 0);
            queue(&mut s, id);
            assert_eq!(s.pending_bytes(), FIRST);
            waiting(&mut s, id);
            s.advance(split).unwrap();
            let mut shutdown = s.shutdown(mode);
            let mut bytes = FIRST.split_at(split).0.to_vec();
            while let Some(&byte) = shutdown.pending_bytes().unwrap().first() {
                bytes.push(byte);
                shutdown.advance(1).unwrap();
            }
            let expected = match mode {
                ShutdownMode::Preserve => [FIRST, SECOND].concat(),
                _ if split == 0 => Vec::new(),
                ShutdownMode::Clear => [FIRST, CLEAR].concat(),
                ShutdownMode::Detach => FIRST.to_vec(),
            };
            assert_eq!(bytes, expected, "{mode:?} at {split}");
            shutdown.write_to(&mut bytes).unwrap();
            assert_eq!(bytes, expected);
            let stats = shutdown.statistics();
            assert_eq!(stats.bytes_written, bytes.len() as u64);
            assert_eq!(stats.queued_bytes, 0);
            assert_eq!(
                stats.transmitted,
                if mode == ShutdownMode::Preserve {
                    2
                } else {
                    u64::from(split != 0)
                }
            );
            assert_eq!(stats.dropped, 2 - stats.transmitted);
            assert_eq!(shutdown.working_bytes(), 0);
        }
    }
}

#[test]
fn shutdown_during_removal_finishes_only_the_transfers_required_by_each_mode() {
    let right_update = b"\x1b[2;7H\x1b[0;40m   \x1b[0m\x1b[9G";
    let right_clear = b"\x1b[0m\x1b[2;7H\x1b[3X";
    for mode in [
        ShutdownMode::Preserve,
        ShutdownMode::Clear,
        ShutdownMode::Detach,
    ] {
        for split in 1..=FIRST.len() + CLEAR.len() {
            let mut s = stream(true);
            let left = add(&mut s, 0);
            let right = add(&mut s, 5);
            queue(&mut s, right);
            s.write_to(&mut std::io::sink()).unwrap();
            queue(&mut s, left);
            waiting(&mut s, right);

            let mut bytes = vec![s.pending_bytes()[0]];
            s.advance(1).unwrap();
            s.remove_surface(left).unwrap();
            while bytes.len() < split {
                bytes.push(s.pending_bytes()[0]);
                s.advance(1).unwrap();
            }
            let mut shutdown = s.shutdown(mode);
            shutdown.write_to(&mut bytes).unwrap();
            let expected = match mode {
                ShutdownMode::Preserve => [FIRST, CLEAR, right_update].concat(),
                ShutdownMode::Clear => [FIRST, CLEAR, right_clear].concat(),
                ShutdownMode::Detach if split <= FIRST.len() => FIRST.to_vec(),
                ShutdownMode::Detach => [FIRST, CLEAR].concat(),
            };
            assert_eq!(bytes, expected, "{mode:?} at {split}");
            let stats = shutdown.statistics();
            assert_eq!(
                stats.transmitted,
                2 + u64::from(mode == ShutdownMode::Preserve)
            );
            assert_eq!(stats.dropped, 3 - stats.transmitted);
            assert_eq!(stats.queued_bytes, 0);
            assert_eq!(shutdown.working_bytes(), 0);
        }
    }
}

#[test]
fn clear_resumes_across_multiple_images_and_skips_unused_cells() {
    let mut s = stream(true);
    let a = add(&mut s, 0);
    let b = add(&mut s, 5);
    add(&mut s, 10);
    for id in [a, b] {
        queue(&mut s, id);
        s.write_to(&mut std::io::sink()).unwrap();
    }
    let before = s.statistics();
    let mut shutdown = s.shutdown(ShutdownMode::Clear);
    let right = b"\x1b[0m\x1b[2;7H\x1b[3X";
    let mut writer = Writer {
        steps: [
            Err(ErrorKind::Interrupted.into()),
            Ok(2),
            Err(ErrorKind::WouldBlock.into()),
            Ok(right.len() - 2),
            Ok(0),
        ]
        .into(),
        ..Writer::default()
    };
    assert!(
        matches!(shutdown.write_to(&mut writer),Err(ShutdownError::Io(e)) if e.kind()==ErrorKind::WouldBlock)
    );
    assert_eq!(shutdown.pending_bytes().unwrap(), right.split_at(2).1);
    assert_eq!(
        shutdown.advance(right.len()).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert!(
        matches!(shutdown.write_to(&mut writer),Err(ShutdownError::Io(e)) if e.kind()==ErrorKind::WriteZero)
    );
    assert_eq!(shutdown.pending_bytes().unwrap(), CLEAR);
    shutdown.write_to(&mut writer).unwrap();
    assert_eq!(writer.received, [right.as_slice(), CLEAR].concat());
    let after = shutdown.statistics();
    assert_eq!(after.transmitted, before.transmitted);
    assert_eq!(after.commands, before.commands + 6);
    assert_eq!(
        after.bytes_encoded,
        before.bytes_encoded + writer.received.len() as u64
    );
    assert_eq!(after.bytes_written, after.bytes_encoded);
}

#[test]
fn clear_finds_a_reused_reservation_before_a_vacant_one() {
    let mut s = stream(true);
    let first = add(&mut s, 0);
    let last = add(&mut s, 5);
    s.remove_surface(first).unwrap();
    let replacement = add(&mut s, 0);
    queue(&mut s, replacement);
    s.write_to(&mut std::io::sink()).unwrap();
    s.remove_surface(last).unwrap();

    let mut bytes = Vec::new();
    s.shutdown(ShutdownMode::Clear)
        .write_to(&mut bytes)
        .unwrap();
    assert_eq!(bytes, CLEAR);
}

#[test]
fn cleanup_support_is_required_only_for_visible_images() {
    let mut s = stream(false);
    let id = add(&mut s, 0);
    queue(&mut s, id);
    s.advance(1).unwrap();
    let mut bytes = Vec::new();
    let mut shutdown = s.shutdown(ShutdownMode::Clear);
    assert!(matches!(
        shutdown.write_to(&mut bytes),
        Err(ShutdownError::CleanupUnsupported(Backend::HalfBlocks))
    ));
    assert_eq!(bytes, FIRST.split_at(1).1);
    assert!(matches!(
        shutdown.pending_bytes(),
        Err(ShutdownError::CleanupUnsupported(_))
    ));
    let mut idle = stream(false);
    add(&mut idle, 0);
    assert_eq!(
        idle.shutdown(ShutdownMode::Clear).pending_bytes().unwrap(),
        b""
    );
}

#[test]
fn limit_failures_keep_the_next_transfer_for_retry() {
    for (mode, expected) in [
        (ShutdownMode::Clear, CLEAR),
        (ShutdownMode::Preserve, SECOND),
    ] {
        let mut s = stream(true);
        let id = add(&mut s, 0);
        queue(&mut s, id);
        s.write_to(&mut std::io::sink()).unwrap();
        waiting(&mut s, id);
        s.set_limits(Limits {
            max_output_bytes: expected.len() - 1,
            ..s.limits()
        })
        .unwrap();
        let mut shutdown = s.shutdown(mode);
        assert!(matches!(
            shutdown.pending_bytes(),
            Err(ShutdownError::Encode(EncodeError::Limit(
                LimitError::OutputBytes
            )))
        ));
        shutdown.set_limits(Limits::default()).unwrap();
        let mut bytes = Vec::new();
        shutdown.write_to(&mut bytes).unwrap();
        assert_eq!(bytes, expected);
    }
}

#[test]
fn clear_targets_the_last_accepted_placement() {
    for started in [false, true] {
        let mut s = stream(true);
        let id = add(&mut s, 0);
        queue(&mut s, id);
        s.write_to(&mut std::io::sink()).unwrap();
        let mut moved = *s.surface(id).unwrap();
        moved.cells.column = 5;
        s.reconfigure_surface(id, moved).unwrap();
        s.next_presentation().unwrap().unwrap().encode().unwrap();
        let mut expected = Vec::new();
        if started {
            s.advance(1).unwrap();
            expected.extend_from_slice(s.pending_bytes());
            expected.extend_from_slice(b"\x1b[0m\x1b[2;7H\x1b[3X");
        } else {
            expected.extend_from_slice(CLEAR);
        }
        let mut bytes = Vec::new();
        s.shutdown(ShutdownMode::Clear)
            .write_to(&mut bytes)
            .unwrap();
        assert_eq!(bytes, expected);
    }
}

#[test]
fn cleanup_respects_working_storage_until_the_last_byte() {
    let mut s = stream(true);
    let id = add(&mut s, 0);
    queue(&mut s, id);
    s.write_to(&mut std::io::sink()).unwrap();
    let mut shutdown = s.shutdown(ShutdownMode::Clear);
    let retained = shutdown.working_bytes();
    let budget = retained + CLEAR.len();
    shutdown
        .set_limits(Limits {
            max_working_bytes: budget - 1,
            ..Limits::default()
        })
        .unwrap();
    assert!(matches!(
        shutdown.pending_bytes(),
        Err(ShutdownError::Encode(EncodeError::Limit(
            LimitError::WorkingBytes
        )))
    ));
    assert_eq!(shutdown.working_bytes(), retained);
    shutdown
        .set_limits(Limits {
            max_working_bytes: budget,
            ..Limits::default()
        })
        .unwrap();
    assert_eq!(shutdown.pending_bytes().unwrap(), CLEAR);
    shutdown.advance(CLEAR.len() - 1).unwrap();
    assert_eq!(shutdown.working_bytes(), budget);
    shutdown.advance(1).unwrap();
    assert_eq!(shutdown.pending_bytes().unwrap(), b"");
    assert_eq!(shutdown.working_bytes(), 0);
}
