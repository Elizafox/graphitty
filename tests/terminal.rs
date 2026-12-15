//! Linux PTY tests and opt-in X11 screenshot checks. See tests/terminal/README.md.
#![cfg(target_os = "linux")]

#[path = "terminal/visible.rs"]
mod visible;

use graphitty::{
    Backend, BackendCapabilities, Backpressure, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale,
    ShutdownError, ShutdownMode, Surface, SurfaceId, SurfaceStream,
};
use nix::{
    fcntl::{FcntlArg, OFlag, fcntl},
    pty::openpty,
    sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr},
};
use std::fs::File;
use std::io::{ErrorKind, Read};

fn stream(backend: Backend) -> SurfaceStream {
    let features = BackendCapabilities {
        colour_depth: if backend == Backend::Sixel {
            ColourDepth::Colours16
        } else {
            ColourDepth::TrueColour
        },
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: true,
        confinement: Confinement::Strict,
    };
    let caps = Capabilities {
        cell_metrics: (backend == Backend::Sixel).then_some(CellMetrics {
            width: 6,
            height: 13,
        }),
        half_blocks: Some(features),
        sixel: Some(features),
        kitty: Some(features),
        ..Capabilities::default()
    };
    SurfaceStream::with_backend(caps.select(backend, &[]).unwrap()).unwrap()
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

fn draw(s: &mut SurfaceStream, id: SurfaceId, frame: FrameView<'_>) {
    s.present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
}

fn queued() -> (SurfaceStream, SurfaceId) {
    let mut s = stream(Backend::Kitty);
    let first = s.add_surface(area(0, 0, 20, 10)).unwrap();
    let second = s.add_surface(area(20, 0, 10, 10)).unwrap();
    // Well beyond the Linux PTY queue. The reader only starts after EAGAIN.
    let pixels: Vec<_> = (0..=255u8)
        .map(|v| [v, !v, 42])
        .cycle()
        .take(256 * 128)
        .collect();
    draw(&mut s, first, rgb(256, &pixels));
    (s, second)
}

#[test]
fn stalled_pty_resumes_the_started_transfer_before_shutdown() {
    for mode in [
        ShutdownMode::Preserve,
        ShutdownMode::Clear,
        ShutdownMode::Detach,
    ] {
        let pty = openpty(None, None).unwrap();
        let mut settings = tcgetattr(&pty.slave).unwrap();
        cfmakeraw(&mut settings);
        tcsetattr(&pty.slave, SetArg::TCSANOW, &settings).unwrap();
        fcntl(&pty.slave, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).unwrap();
        let mut writer = File::from(pty.slave);
        let mut reader = File::from(pty.master);
        let (mut s, second) = queued();
        let original = s.pending_bytes().to_vec();
        assert_eq!(
            s.write_to(&mut writer).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(s.statistics().transmitted, 0);
        let sent = original.len().strict_sub(s.pending_bytes().len());
        assert!(sent > 0, "the transfer must have started");
        let next = rgb(1, &[[0, 255, 0]]);
        s.submit(second, next, Damage::Full, Backpressure::KeepLatest)
            .unwrap();
        let mut shutdown = s.shutdown(mode);
        assert_eq!(shutdown.pending_bytes().unwrap(), original.split_at(sent).1);

        let mut received = Vec::new();
        loop {
            // Drain exactly what the writer acknowledged before resuming it.
            let offset = received.len();
            received.resize(
                usize::try_from(shutdown.statistics().bytes_written).unwrap(),
                0,
            );
            reader.read_exact(received.split_at_mut(offset).1).unwrap();
            if shutdown.pending_bytes().unwrap().is_empty() {
                break;
            }
            if let Err(err) = shutdown.write_to(&mut writer) {
                assert!(
                    matches!(err, ShutdownError::Io(ref e) if e.kind()==ErrorKind::WouldBlock),
                    "{err}"
                );
            }
        }

        let (mut uninterrupted, other) = queued();
        let mut expected = Vec::new();
        uninterrupted.write_to(&mut expected).unwrap();
        if mode == ShutdownMode::Preserve {
            draw(&mut uninterrupted, other, next);
            uninterrupted.write_to(&mut expected).unwrap();
        }
        uninterrupted
            .shutdown(mode)
            .write_to(&mut expected)
            .unwrap();
        assert_eq!(received, expected);
    }
}
