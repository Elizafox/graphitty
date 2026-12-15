//! Byte-level progress and transfer isolation without a terminal.

use graphitty::{
    CellRect, Confinement, Damage, FrameLayout, FrameView, PixelFormat, PresentError, Scale,
    Surface, SurfaceId, SurfaceStream,
};
use std::io::{self, ErrorKind};

mod support;
use support::Writer;

const TRANSFER: &[u8] = b"\x1b_Ga=T,f=24,s=1,v=1;AQID\x1b\\";

fn setup() -> (SurfaceStream, SurfaceId) {
    let mut stream = SurfaceStream::new(None, Confinement::Strict).unwrap();
    let surface = add(&mut stream, 0);
    (stream, surface)
}

fn add(stream: &mut SurfaceStream, column: usize) -> SurfaceId {
    let cells = CellRect {
        column,
        row: 0,
        columns: 1,
        rows: 1,
    };
    stream
        .add_surface(Surface::new(cells, Scale::Stretch))
        .unwrap()
}

fn frame() -> FrameView<'static> {
    let layout = FrameLayout {
        width: 1,
        height: 1,
        stride: 3,
        format: PixelFormat::Rgb888,
    };
    FrameView::new(layout, &[1, 2, 3], None).unwrap()
}

fn queue(stream: &mut SurfaceStream, surface: SurfaceId, bytes: &[u8]) {
    stream
        .present(surface, frame(), Damage::Auto)
        .unwrap()
        .unwrap()
        .queue_output(bytes.to_vec())
        .unwrap();
}

#[test]
fn manual_progress_can_switch_to_blocking_at_every_byte_boundary() {
    for split in 0..=TRANSFER.len() {
        let (mut stream, id) = setup();
        queue(&mut stream, id, TRANSFER);
        let (prefix, suffix) = stream.pending_bytes().split_at(split);
        let mut received = prefix.to_vec();
        assert_eq!(suffix, TRANSFER.split_at(split).1);
        stream.advance(split).unwrap();
        assert_eq!(stream.pending_bytes(), TRANSFER.split_at(split).1);
        stream.write_to(&mut received).unwrap();
        assert_eq!(received, TRANSFER);
        assert_eq!(stream.pending_bytes(), b"");
        assert!(stream.present(id, frame(), Damage::Auto).unwrap().is_none());
    }
}

#[test]
fn invalid_and_zero_counts_do_not_lose_progress() {
    let (mut stream, id) = setup();
    stream.advance(0).unwrap();
    assert_eq!(
        stream.advance(1).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    queue(&mut stream, id, b"abcd");
    stream.advance(2).unwrap();
    stream.advance(0).unwrap();
    for count in [3, usize::MAX] {
        assert_eq!(
            stream.advance(count).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(stream.pending_bytes(), b"cd");
    }
    stream.advance(1).unwrap();
    assert_eq!(stream.pending_bytes(), b"d");
    stream.advance(1).unwrap();
    assert_eq!(stream.pending_bytes(), b"");
    assert!(stream.present(id, frame(), Damage::Auto).unwrap().is_none());
}

#[test]
fn interrupts_and_one_byte_writes_preserve_the_transfer() {
    let (mut stream, id) = setup();
    queue(&mut stream, id, TRANSFER);
    let mut writer = Writer::default();
    for _ in TRANSFER {
        writer.steps.push_back(Err(ErrorKind::Interrupted.into()));
        writer.steps.push_back(Ok(1));
    }
    stream.write_to(&mut writer).unwrap();
    assert_eq!(writer.received, TRANSFER);
    assert!(writer.steps.is_empty());
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn stalled_surface_keeps_exclusive_access_until_the_final_byte() {
    let (mut stream, first) = setup();
    queue(&mut stream, first, TRANSFER);
    let mut writer = Writer {
        steps: [Ok(3), Err(ErrorKind::WouldBlock.into())].into(),
        ..Writer::default()
    };
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    let second = add(&mut stream, 1);
    let (prefix, suffix) = TRANSFER.split_at(3);
    assert_eq!(writer.received, prefix);
    assert_eq!(stream.pending_bytes(), suffix);
    for id in [first, second] {
        assert_eq!(
            stream.present(id, frame(), Damage::Auto).unwrap_err(),
            PresentError::OutputPending
        );
    }
    writer.steps.extend([Ok(suffix.len() - 1), Ok(0)]);
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::WriteZero
    );
    assert_eq!(stream.pending_bytes(), b"\\");
    assert_eq!(
        stream.present(second, frame(), Damage::Full).unwrap_err(),
        PresentError::OutputPending
    );
    stream.write_to(&mut writer).unwrap();
    assert!(
        stream
            .present(first, frame(), Damage::Auto)
            .unwrap()
            .is_none()
    );
    queue(&mut stream, second, b"second");
    stream.write_to(&mut writer).unwrap();
    assert_eq!(writer.received, [TRANSFER, b"second"].concat());
    assert!(
        stream
            .present(second, frame(), Damage::Auto)
            .unwrap()
            .is_none()
    );
}

#[test]
fn errors_preserve_the_suffix_and_the_original_io_error() {
    let (mut stream, id) = setup();
    queue(&mut stream, id, b"abcdef");
    let mut writer = Writer {
        steps: [
            Ok(2),
            Err(io::Error::new(ErrorKind::BrokenPipe, "connection gone")),
            Ok(5),
        ]
        .into(),
        ..Writer::default()
    };
    let error = stream.write_to(&mut writer).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    assert_eq!(error.to_string(), "connection gone");
    assert_eq!(stream.pending_bytes(), b"cdef");
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(writer.received, b"ab");
    assert_eq!(stream.pending_bytes(), b"cdef");
    assert_eq!(
        stream.present(id, frame(), Damage::Full).unwrap_err(),
        PresentError::OutputPending
    );
}

#[test]
fn empty_encoding_completes_without_calling_the_writer() {
    let (mut stream, id) = setup();
    queue(&mut stream, id, &[]);
    let mut writer = Writer {
        steps: [Err(ErrorKind::BrokenPipe.into())].into(),
        ..Writer::default()
    };
    stream.write_to(&mut writer).unwrap();
    assert_eq!(writer.steps.len(), 1);
    assert_eq!(stream.pending_bytes(), b"");
    assert!(stream.present(id, frame(), Damage::Auto).unwrap().is_none());
}

#[test]
fn every_partition_of_a_short_transfer_matches_uninterrupted_output() {
    let payload = b"\x1b[31mX\x1b[0m";
    let (mut reference, id) = setup();
    queue(&mut reference, id, payload);
    let mut expected = Vec::new();
    reference.write_to(&mut expected).unwrap();
    assert_eq!(expected, payload);

    // Each bit decides whether to split at one of the gaps between bytes.
    for mask in 0..(1 << (payload.len() - 1)) {
        let (mut stream, id) = setup();
        queue(&mut stream, id, payload);
        let mut writer = Writer::default();
        let mut start = 0;
        for end in 1..payload.len() {
            if mask & (1 << (end - 1)) == 0 {
                continue;
            }
            let (stall, kind) = if end % 2 == 0 {
                (Ok(0), ErrorKind::WriteZero)
            } else {
                (Err(ErrorKind::WouldBlock.into()), ErrorKind::WouldBlock)
            };
            writer
                .steps
                .extend([Err(ErrorKind::Interrupted.into()), Ok(end - start), stall]);
            assert_eq!(stream.write_to(&mut writer).unwrap_err().kind(), kind);
            let (prefix, suffix) = expected.split_at(end);
            assert_eq!(writer.received, prefix, "mask {mask:#b}");
            assert_eq!(stream.pending_bytes(), suffix, "mask {mask:#b}");
            assert_eq!(stream.statistics().bytes_written, end as u64);
            assert_eq!(stream.statistics().transmitted, 0);
            start = end;
        }
        stream.write_to(&mut writer).unwrap();
        assert_eq!(writer.received, expected, "mask {mask:#b}");
        assert_eq!(stream.statistics(), reference.statistics());
    }
}
