//! Kitty direct transmission through the public stream API.
#[path = "kitty/edits.rs"]
mod edits;
mod support;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use graphitty::{
    Backend, BackendCapabilities, Backpressure, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, EncodeError, FrameLayout, FrameView, LimitError, Limits, PixelFormat, PlacementSupport,
    Scale, SelectedBackend, Surface, SurfaceError, SurfaceId, SurfaceStream,
};
use std::io::ErrorKind;

const FIRST_PUT: &str = "\x1b[1;1H\x1b_Ga=p,i=1,p=1,C=1,q=2,c=1,r=1\x1b\\";

fn backend() -> SelectedBackend {
    configured(None, false)
}

fn configured(cell_metrics: Option<graphitty::CellMetrics>, cleanup: bool) -> SelectedBackend {
    capabilities(cell_metrics, cleanup)
        .select(Backend::Kitty, &[])
        .unwrap()
}

fn capabilities(cell_metrics: Option<graphitty::CellMetrics>, cleanup: bool) -> Capabilities {
    Capabilities {
        cell_metrics,
        kitty: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::PixelOffsets,
            partial_updates: false,
            cleanup,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    }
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

fn frame(format: PixelFormat, pixels: &[u8]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            format,
            width: pixels.len().strict_div(format.bytes_per_pixel()),
            height: 1,
            stride: pixels.len(),
        },
        pixels,
        None,
    )
    .unwrap()
}

fn encode(
    stream: &mut SurfaceStream,
    id: SurfaceId,
    image: FrameView<'_>,
) -> Result<(), EncodeError> {
    stream
        .present(id, image, Damage::Full)
        .unwrap()
        .unwrap()
        .encode()
}

#[test]
fn uploads_preserve_channel_order_alpha_and_ignore_padding() {
    let mut stream = SurfaceStream::with_backend(backend()).unwrap();
    let mut target = surface(0);
    target.background = [30, 30, 46];
    let id = stream.add_surface(target).unwrap();
    let rgb = FrameView::new(
        FrameLayout {
            width: 1,
            height: 2,
            stride: 4,
            format: PixelFormat::Rgb888,
        },
        &[255, 0, 0, 42, 0, 0, 255],
        None,
    )
    .unwrap();
    encode(&mut stream, id, rgb).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        format!("\x1b_Ga=t,f=24,s=1,v=2,i=1,q=2,m=0;/wAAAAD/\x1b\\{FIRST_PUT}").as_bytes()
    );
    let indexed = FrameView::new(
        FrameLayout {
            width: 1,
            height: 1,
            stride: 1,
            format: PixelFormat::Indexed8,
        },
        &[1],
        Some(&[[0; 4], [1, 2, 3, 4]]),
    )
    .unwrap();
    for (image, format, payload) in [
        (frame(PixelFormat::Rgba8888, &[1, 2, 3, 4]), 32, "AQIDBA=="),
        (frame(PixelFormat::Bgra8888, &[3, 2, 1, 4]), 32, "AQIDBA=="),
        (indexed, 32, "AQIDBA=="),
        (frame(PixelFormat::Rgb565, &[0, 248]), 24, "/wAA"),
        (frame(PixelFormat::Gray8, &[255]), 24, "////"),
    ] {
        stream.advance(stream.pending_bytes().len()).unwrap();
        encode(&mut stream, id, image).unwrap();
        assert_eq!(
            stream.pending_bytes(),
            format!("\x1b_Ga=t,f={format},s=1,v=1,i=1,q=2,m=0;{payload}\x1b\\{FIRST_PUT}")
                .as_bytes()
        );
    }
}

#[test]
fn host_range_is_exclusive_and_registration_failures_spend_no_ids() {
    assert!(
        matches!(
            SurfaceStream::with_kitty_ids(backend(), 0..=1),
            Err(SurfaceError::InvalidKittyRange)
        ),
        "zero is reserved"
    );
    let mut stream = SurfaceStream::with_kitty_ids(backend(), 4_294_967_294..=u32::MAX).unwrap();
    let first = stream.add_surface(surface(0)).unwrap();
    assert_eq!(
        stream.add_surface(surface(0)),
        Err(SurfaceError::Overlap(first))
    );
    let second = stream.add_surface(surface(1)).unwrap();
    assert_eq!(stream.kitty_id(first), Ok(Some(4_294_967_294)));
    assert_eq!(stream.kitty_id(second), Ok(Some(u32::MAX)));
    assert_eq!(
        stream.add_surface(surface(2)),
        Err(SurfaceError::KittyIdsExhausted)
    );
    for id in [second, first, second] {
        let number = stream.kitty_id(id).unwrap().unwrap();
        let column = if id == first { 1 } else { 2 };
        encode(&mut stream, id, frame(PixelFormat::Gray8, &[0])).unwrap();
        assert_eq!(
            stream.pending_bytes(),
            format!("\x1b_Ga=t,f=24,s=1,v=1,i={number},q=2,m=0;AAAA\x1b\\\x1b[1;{column}H\x1b_Ga=p,i={number},p={number},C=1,q=2,c=1,r=1\x1b\\").as_bytes()
        );
        stream.advance(stream.pending_bytes().len()).unwrap();
    }
}

#[test]
fn removing_an_undrawn_surface_releases_only_its_kitty_id() {
    let mut stream = SurfaceStream::with_kitty_ids(backend(), 41..=42).unwrap();
    let first = stream.add_surface(surface(0)).unwrap();
    let second = stream.add_surface(surface(1)).unwrap();
    stream.remove_surface(first).unwrap();
    let replacement = stream.add_surface(surface(2)).unwrap();
    assert_eq!(stream.kitty_id(first), Err(SurfaceError::UnknownSurface));
    assert_eq!(stream.kitty_id(second), Ok(Some(42)));
    assert_eq!(stream.kitty_id(replacement), Ok(Some(41)));
    assert_eq!(
        stream.add_surface(surface(0)),
        Err(SurfaceError::KittyIdsExhausted)
    );
    assert_eq!(stream.pending_bytes(), b"");
}

#[test]
fn removal_keeps_the_kitty_id_until_the_delete_terminator() {
    let mut stream = SurfaceStream::with_kitty_ids(configured(None, true), 42..=42).unwrap();
    let id = stream.add_surface(surface(0)).unwrap();
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[255])).unwrap();
    stream.write_to(&mut std::io::sink()).unwrap();
    stream.remove_surface(id).unwrap();
    let delete = b"\x1b_Ga=d,d=I,i=42,p=42,q=2\x1b\\";
    assert_eq!(stream.pending_bytes(), delete);
    stream.advance(delete.len() - 1).unwrap();
    assert_eq!(
        stream.add_surface(surface(0)),
        Err(SurfaceError::Overlap(id))
    );
    assert_eq!(
        stream.add_surface(surface(1)),
        Err(SurfaceError::KittyIdsExhausted)
    );
    stream.advance(1).unwrap();
    let replacement = stream.add_surface(surface(0)).unwrap();
    assert_eq!(stream.kitty_id(replacement), Ok(Some(42)));
    assert_eq!(stream.kitty_id(id), Err(SurfaceError::UnknownSurface));
}

#[test]
fn a_completed_delete_frees_only_its_own_id_while_the_next_delete_is_stalled() {
    let mut stream = SurfaceStream::with_kitty_ids(configured(None, true), 41..=42).unwrap();
    let left = stream.add_surface(surface(0)).unwrap();
    let right = stream.add_surface(surface(1)).unwrap();
    let image = frame(PixelFormat::Gray8, &[255]);
    for id in [left, right] {
        encode(&mut stream, id, image).unwrap();
        stream.write_to(&mut std::io::sink()).unwrap();
    }

    stream.remove_surface(right).unwrap();
    stream.remove_surface(left).unwrap();
    let first = b"\x1b_Ga=d,d=I,i=42,p=42,q=2\x1b\\";
    let second = b"\x1b_Ga=d,d=I,i=41,p=41,q=2\x1b\\";
    let mut writer = support::Writer {
        steps: [
            Ok(first.len()),
            Ok(second.len() - 1),
            Err(ErrorKind::WouldBlock.into()),
        ]
        .into(),
        ..support::Writer::default()
    };
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    let replacement = stream.add_surface(surface(1)).unwrap();
    assert_eq!(stream.kitty_id(replacement), Ok(Some(42)));
    assert_eq!(stream.kitty_id(right), Err(SurfaceError::UnknownSurface));
    assert_eq!(
        stream.add_surface(surface(2)),
        Err(SurfaceError::KittyIdsExhausted)
    );
    stream
        .submit(replacement, image, Damage::Auto, Backpressure::KeepLatest)
        .unwrap();
    stream.write_to(&mut writer).unwrap();
    assert_eq!(writer.received, [first.as_slice(), second].concat());
    let other = stream.add_surface(surface(0)).unwrap();
    assert_eq!(stream.kitty_id(other), Ok(Some(41)));
    next(&mut stream);
    assert!(
        stream
            .pending_bytes()
            .starts_with(b"\x1b_Ga=t,f=24,s=1,v=1,i=42,")
    );
    stream.write_to(&mut writer).unwrap();
    assert_eq!(stream.statistics().transmitted, 3);
}

#[test]
fn direct_chunks_round_trip_across_stalls_and_end_exactly_once() {
    for (format, width) in [
        (PixelFormat::Rgb888, 1024_usize),
        (PixelFormat::Rgb888, 2049),
        (PixelFormat::Rgba8888, 769),
        (PixelFormat::Rgba8888, 1536),
    ] {
        let mut stream = SurfaceStream::with_backend(backend()).unwrap();
        let id = stream.add_surface(surface(0)).unwrap();
        let other = stream.add_surface(surface(1)).unwrap();
        let raw: Vec<_> = (0..=255_u8)
            .cycle()
            .take(width.strict_mul(format.bytes_per_pixel()))
            .collect();
        let image = frame(format, &raw);
        encode(&mut stream, id, image).unwrap();
        let expected = stream.pending_bytes().to_vec();
        let mut writer = support::Writer::default();
        writer
            .steps
            .extend([Ok(17), Ok(4080), Err(ErrorKind::WouldBlock.into())]);
        assert_eq!(
            stream.write_to(&mut writer).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        stream
            .submit(other, image, Damage::Full, Backpressure::KeepLatest)
            .unwrap();
        assert_eq!(stream.statistics().transmitted, 0);
        stream.write_to(&mut writer).unwrap();
        assert_eq!(writer.received, expected);
        let text = std::str::from_utf8(&writer.received)
            .unwrap()
            .strip_suffix(FIRST_PUT)
            .unwrap()
            .strip_suffix("\x1b\\")
            .unwrap();
        let chunks: Vec<_> = text.split("\x1b\\").collect();
        assert_eq!(chunks.len(), raw.len().div_ceil(3072));
        assert_eq!(
            stream.statistics().commands,
            (chunks.len() as u64).strict_add(2)
        );
        let mut decoded = Vec::new();
        for (index, chunk) in chunks.iter().enumerate() {
            let (header, data) = chunk.split_once(';').unwrap();
            let more = index.strict_add(1) < chunks.len();
            if index == 0 {
                let bits = format.bytes_per_pixel().strict_mul(8);
                assert_eq!(
                    header,
                    format!(
                        "\x1b_Ga=t,f={bits},s={width},v=1,i=1,q=2,m={}",
                        u8::from(more)
                    )
                );
            } else {
                assert_eq!(header, format!("\x1b_Gq=2,m={}", u8::from(more)));
            }
            assert!(
                data.len() <= 4096 && (!more || data.len() == 4096),
                "invalid chunk length"
            );
            decoded.extend(STANDARD.decode(data).unwrap());
        }
        assert_eq!(decoded, raw);
        stream
            .next_presentation()
            .unwrap()
            .unwrap()
            .encode()
            .unwrap();
        assert!(
            std::str::from_utf8(stream.pending_bytes())
                .unwrap()
                .contains(",i=2,"),
            "wrong next image"
        );
    }
}

#[test]
fn exact_limits_include_framing_and_do_not_commit_rejected_images() {
    let mut stream = SurfaceStream::with_backend(backend()).unwrap();
    let id = stream.add_surface(surface(0)).unwrap();
    let size = b"\x1b_Ga=t,f=24,s=1,v=1,i=1,q=2,m=0;AAAA\x1b\\"
        .len()
        .strict_add(FIRST_PUT.len());
    let total = stream.working_bytes().strict_add(1).strict_add(size);
    let image = frame(PixelFormat::Gray8, &[0]);
    for (bytes, working, error) in [
        (size.strict_sub(1), total, LimitError::OutputBytes),
        (size, total.strict_sub(1), LimitError::WorkingBytes),
    ] {
        stream
            .set_limits(Limits {
                max_output_bytes: bytes,
                max_working_bytes: working,
                ..Limits::default()
            })
            .unwrap();
        assert_eq!(
            encode(&mut stream, id, image),
            Err(EncodeError::Limit(error))
        );
        assert_eq!(stream.pending_bytes(), b"");
        assert_eq!(stream.statistics().bytes_encoded, 0);
    }
    stream
        .set_limits(Limits {
            max_output_bytes: size,
            max_working_bytes: total,
            ..Limits::default()
        })
        .unwrap();
    stream
        .present(id, image, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(stream.working_bytes(), total);
    stream.advance(size).unwrap();
    assert!(
        stream.present(id, image, Damage::Auto).unwrap().is_none(),
        "identical image re-uploaded"
    );
}

#[test]
fn explicit_patch_uploads_the_complete_result_with_basic_kitty() {
    let mut stream = SurfaceStream::with_backend(backend()).unwrap();
    let id = stream.add_surface(surface(0)).unwrap();
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0, 0])).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    let patch = graphitty::PixelRect {
        x: 1,
        y: 0,
        width: 1,
        height: 1,
    };
    stream
        .present(
            id,
            frame(PixelFormat::Gray8, &[42, 255]),
            Damage::Rectangles(&[patch]),
        )
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        format!("\x1b_Ga=t,f=24,s=2,v=1,i=1,q=2,m=0;AAAA////\x1b\\{FIRST_PUT}").as_bytes()
    );
    stream.advance(stream.pending_bytes().len()).unwrap();
    let stats = stream.statistics();
    assert_eq!(stats.full_updates, 2);
    assert_eq!(stats.partial_updates, 0);
    assert_eq!(stats.pixels_updated, 4);
}

fn next(stream: &mut SurfaceStream) {
    stream
        .next_presentation()
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
}

#[test]
fn moves_and_resizes_after_started_upload_replace_the_same_placement() {
    let metrics = graphitty::CellMetrics {
        width: 8,
        height: 16,
    };
    let mut stream = SurfaceStream::with_backend(configured(Some(metrics), true)).unwrap();
    let mut original = surface(2);
    original.cells.row = 3;
    original.offset = graphitty::PixelOffset { x: 3, y: 5 };
    let id = stream.add_surface(original).unwrap();
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[255])).unwrap();
    assert_eq!(stream.pending_bytes(),b"\x1b_Ga=t,f=24,s=1,v=1,i=1,q=2,m=0;////\x1b\\\x1b[4;3H\x1b_Ga=p,i=1,p=1,C=1,q=2,c=1,r=1,X=3,Y=5\x1b\\");
    stream.advance(1).unwrap();
    let mut target = surface(6);
    target.cells.columns = 4;
    target.cells.rows = 2;
    stream.reconfigure_surface(id, target).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    next(&mut stream);
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[1;7H\x1b_Ga=p,i=1,p=1,C=1,q=2,c=4,r=2\x1b\\"
    );
    stream
        .advance(stream.pending_bytes().len().strict_sub(1))
        .unwrap();
    assert_eq!(stream.surface(id), Ok(&original));
    assert_eq!(stream.add_surface(original), Err(SurfaceError::Overlap(id)));
    stream.advance(1).unwrap();
    assert_eq!(stream.surface(id), Ok(&target));
    stream.add_surface(original).unwrap();

    target.scale = Scale::Native;
    stream.reconfigure_surface(id, target).unwrap();
    next(&mut stream);
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[1;8H\x1b_Ga=p,i=1,p=1,C=1,q=2,X=7,Y=15\x1b\\"
    );
}

#[test]
fn exact_fit_inside_a_cell_uses_native_size_and_resamples_after_resize() {
    let metrics = graphitty::CellMetrics {
        width: 4,
        height: 6,
    };
    let mut stream = SurfaceStream::with_backend(configured(Some(metrics), true)).unwrap();
    let mut target = surface(0);
    target.scale = Scale::Fit;
    let id = stream.add_surface(target).unwrap();
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0, 255])).unwrap();
    let text = std::str::from_utf8(stream.pending_bytes()).unwrap();
    let data = text
        .strip_prefix("\x1b_Ga=t,f=24,s=4,v=2,i=1,q=2,m=0;")
        .unwrap()
        .strip_suffix("\x1b\\\x1b[1;1H\x1b_Ga=p,i=1,p=1,C=1,q=2,X=0,Y=2\x1b\\")
        .unwrap();
    assert_eq!(
        STANDARD.decode(data).unwrap(),
        [[0; 6], [255; 6], [0; 6], [255; 6]].as_flattened()
    );
    stream.advance(stream.pending_bytes().len()).unwrap();
    target.cells.columns = 2;
    stream.reconfigure_surface(id, target).unwrap();
    next(&mut stream);
    assert!(
        stream
            .pending_bytes()
            .starts_with(b"\x1b_Ga=t,f=24,s=8,v=4,"),
        "new extent needs new pixels"
    );
}

#[test]
fn external_damage_and_queued_edits_cancel_placement_reuse() {
    let mut stream = SurfaceStream::with_backend(backend()).unwrap();
    let id = stream.add_surface(surface(0)).unwrap();
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0])).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    stream.reconfigure_surface(id, surface(1)).unwrap();
    stream.invalidate_surface(id).unwrap();
    next(&mut stream);
    assert!(
        stream.pending_bytes().starts_with(b"\x1b_Ga=t,"),
        "invalidated image must be uploaded"
    );
    stream.advance(stream.pending_bytes().len()).unwrap();
    stream.reconfigure_surface(id, surface(2)).unwrap();
    let patch = graphitty::PixelRect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    stream
        .submit(
            id,
            frame(PixelFormat::Gray8, &[255]),
            Damage::Rectangles(&[patch]),
            Backpressure::KeepLatest,
        )
        .unwrap();
    next(&mut stream);
    assert_eq!(stream.pending_bytes(),b"\x1b_Ga=t,f=24,s=1,v=1,i=1,q=2,m=0;////\x1b\\\x1b[1;3H\x1b_Ga=p,i=1,p=1,C=1,q=2,c=1,r=1\x1b\\");
}

#[test]
fn clear_finishes_started_put_and_only_deletes_owned_pairs() {
    use std::collections::BTreeSet;
    let mut stream = SurfaceStream::with_kitty_ids(configured(None, true), 41..=43).unwrap();
    let first = stream.add_surface(surface(0)).unwrap();
    let second = stream.add_surface(surface(1)).unwrap();
    stream.add_surface(surface(2)).unwrap();
    let image = frame(PixelFormat::Gray8, &[0]);
    encode(&mut stream, first, image).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    encode(&mut stream, second, image).unwrap();
    stream
        .advance(stream.pending_bytes().len().strict_sub(1))
        .unwrap();
    let mut shutdown = stream.shutdown(graphitty::ShutdownMode::Clear);
    assert_eq!(shutdown.pending_bytes().unwrap(), b"\\");
    shutdown.advance(1).unwrap();
    let mut writer = support::Writer::default();
    writer
        .steps
        .extend([Ok(3), Err(ErrorKind::WouldBlock.into())]);
    assert!(
        matches!(shutdown.write_to(&mut writer),Err(graphitty::ShutdownError::Io(e)) if e.kind()==ErrorKind::WouldBlock),
        "delete should be resumable"
    );
    shutdown.write_to(&mut writer).unwrap();
    let unrelated = BTreeSet::from([(40, 41), (80, 42), (99, 99)]);
    let mut visible = unrelated.clone();
    visible.extend([(41, 41), (42, 42)]);
    for command in std::str::from_utf8(&writer.received)
        .unwrap()
        .strip_suffix("\x1b\\")
        .unwrap()
        .split("\x1b\\")
    {
        let pair = command
            .strip_prefix("\x1b_Ga=d,d=I,i=")
            .unwrap()
            .strip_suffix(",q=2")
            .unwrap();
        let (image, placement) = pair.split_once(",p=").unwrap();
        assert!(
            visible.remove(&(
                image.parse::<u32>().unwrap(),
                placement.parse::<u32>().unwrap()
            )),
            "removed unknown pair"
        );
    }
    assert_eq!(visible, unrelated);
    assert_eq!(shutdown.working_bytes(), 0);
}

#[test]
fn clear_checks_support_and_retries_without_losing_the_owned_image() {
    use graphitty::{ShutdownError, ShutdownMode};
    for cleanup in [false, true] {
        let mut stream = SurfaceStream::with_backend(configured(None, cleanup)).unwrap();
        let id = stream.add_surface(surface(0)).unwrap();
        encode(&mut stream, id, frame(PixelFormat::Gray8, &[255])).unwrap();
        stream.advance(stream.pending_bytes().len()).unwrap();
        stream
            .set_limits(Limits {
                max_output_bytes: 1,
                ..Limits::default()
            })
            .unwrap();
        let mut shutdown = stream.shutdown(ShutdownMode::Clear);
        if cleanup {
            assert!(
                matches!(
                    shutdown.pending_bytes(),
                    Err(ShutdownError::Encode(EncodeError::Limit(
                        LimitError::OutputBytes
                    )))
                ),
                "cleanup must respect the output budget"
            );
            shutdown.set_limits(Limits::default()).unwrap();
            assert_eq!(
                shutdown.pending_bytes().unwrap(),
                b"\x1b_Ga=d,d=I,i=1,p=1,q=2\x1b\\"
            );
        } else {
            assert!(
                matches!(
                    shutdown.pending_bytes(),
                    Err(ShutdownError::CleanupUnsupported(Backend::Kitty))
                ),
                "cleanup requires explicit support"
            );
        }
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn out_of_range_placement_rejects_the_whole_transfer() {
    let mut stream = SurfaceStream::with_backend(backend()).unwrap();
    let id = stream.add_surface(surface(u32::MAX as usize)).unwrap();
    assert_eq!(
        encode(&mut stream, id, frame(PixelFormat::Gray8, &[0])),
        Err(EncodeError::UnsupportedPlacement)
    );
    assert_eq!(stream.pending_bytes(), b"");
}
