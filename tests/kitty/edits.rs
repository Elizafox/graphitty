#[cfg(feature = "kitty-compression")]
#[path = "compression.rs"]
mod compression;
#[path = "decoder.rs"]
mod decoder;
#[path = "../support/sequence.rs"]
mod sequence;

use super::{FIRST_PUT, capabilities, encode, frame, next, surface};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use graphitty::{
    Backend, Backpressure, CellMetrics, Damage, EncodeError, FrameLayout, FrameView, LimitError,
    Limits, PixelFormat, PixelRect, Requirement, Scale, SurfaceId, SurfaceStream,
};

fn setup(metrics: Option<CellMetrics>) -> (SurfaceStream, SurfaceId) {
    setup_with(metrics, std::convert::identity)
}

fn setup_with(
    metrics: Option<CellMetrics>,
    configure: impl FnOnce(graphitty::SelectedBackend) -> graphitty::SelectedBackend,
) -> (SurfaceStream, SurfaceId) {
    let mut reports = capabilities(metrics, true);
    reports.kitty.as_mut().unwrap().partial_updates = true;
    let backend = reports
        .select(Backend::Kitty, &[Requirement::PartialUpdates])
        .unwrap();
    let mut stream = SurfaceStream::with_backend(configure(backend)).unwrap();
    let mut target = surface(0);
    if metrics.is_some() {
        target.scale = Scale::Fit;
    }
    let id = stream.add_surface(target).unwrap();
    (stream, id)
}

fn drain(stream: &mut SurfaceStream) {
    stream.advance(stream.pending_bytes().len()).unwrap();
}

#[test]
fn automatic_alpha_replacement_is_bounded_and_invalidated_images_are_recreated() {
    let (mut stream, id) = setup(None);
    let layout = FrameLayout {
        width: 16,
        height: 2,
        stride: 64,
        format: PixelFormat::Rgba8888,
    };
    let mut pixels = [[255; 4]; 32];
    encode(
        &mut stream,
        id,
        FrameView::new(layout, pixels.as_flattened(), None).unwrap(),
    )
    .unwrap();
    drain(&mut stream);
    pixels[19] = [1, 2, 3, 0];
    let changed = FrameView::new(layout, pixels.as_flattened(), None).unwrap();
    let expected = b"\x1b_Ga=f,i=1,r=1,X=1,x=3,y=1,f=32,s=1,v=1,q=2,m=0;AQIDAA==\x1b\\";
    for bytes in [expected.len().strict_sub(1), expected.len()] {
        stream
            .set_limits(Limits {
                max_output_bytes: bytes,
                ..Limits::default()
            })
            .unwrap();
        let result = stream
            .present(id, changed, Damage::Auto)
            .unwrap()
            .unwrap()
            .encode();
        if bytes < expected.len() {
            assert_eq!(result, Err(EncodeError::Limit(LimitError::OutputBytes)));
            assert_eq!(stream.pending_bytes(), b"");
        } else {
            result.unwrap();
        }
    }
    assert_eq!(stream.pending_bytes(), expected);
    stream.set_limits(Limits::default()).unwrap();
    stream.advance(1).unwrap();
    stream.invalidate_surface(id).unwrap();
    drain(&mut stream);
    assert_eq!(stream.statistics().partial_updates, 1);
    stream
        .present(id, changed, Damage::Rectangles(&[]))
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let full = format!(
        "\x1b_Ga=t,f=32,s=16,v=2,i=1,q=2,m=0;{}\x1b\\{FIRST_PUT}",
        STANDARD.encode(pixels.as_flattened())
    );
    assert_eq!(stream.pending_bytes(), full.as_bytes());
    drain(&mut stream);
    assert_eq!(stream.statistics().full_updates, 2);
    assert!(
        stream.present(id, changed, Damage::Auto).unwrap().is_none(),
        "recovered frame is the new baseline"
    );
}

#[test]
fn multi_chunk_rgb_edits_keep_frame_action_and_resume_at_chunk_boundary() {
    let (mut stream, id) = setup(None);
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0; 2500])).unwrap();
    drain(&mut stream);
    let rect = PixelRect {
        x: 5,
        y: 0,
        width: 2050,
        height: 1,
    };
    stream
        .present(
            id,
            frame(PixelFormat::Gray8, &[255; 2500]),
            Damage::Rectangles(&[rect]),
        )
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let chunk = "/".repeat(4096);
    let first = format!("\x1b_Ga=f,i=1,r=1,X=1,x=5,y=0,f=24,s=2050,v=1,q=2,m=1;{chunk}\x1b\\");
    let rest = format!("\x1b_Ga=f,q=2,m=1;{chunk}\x1b\\\x1b_Ga=f,q=2,m=0;////////\x1b\\");
    assert!(
        stream.pending_bytes().starts_with(first.as_bytes()),
        "first edit chunk has dimensions and offset"
    );
    stream.advance(first.len()).unwrap();
    assert_eq!(stream.pending_bytes(), rest.as_bytes());
    assert_eq!(stream.statistics().partial_updates, 0);
    drain(&mut stream);
    assert_eq!(stream.statistics().partial_updates, 1);
    assert_eq!(stream.statistics().pixels_updated, 4550);
    assert_eq!(stream.statistics().commands, 8);
}

#[test]
fn edits_use_uploaded_coordinates_after_local_scaling() {
    let (mut stream, id) = setup(Some(CellMetrics {
        width: 4,
        height: 6,
    }));
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0, 0])).unwrap();
    drain(&mut stream);
    stream
        .present(id, frame(PixelFormat::Gray8, &[0, 255]), Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b_Ga=f,i=1,r=1,X=1,x=2,y=0,f=24,s=2,v=2,q=2,m=0;////////////////\x1b\\"
    );
}

#[test]
fn separated_edits_merge_only_adjacent_spans_and_fall_back_when_cheaper() {
    let (mut stream, id) = setup(None);
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0; 32])).unwrap();
    drain(&mut stream);
    let pixel = |x| PixelRect {
        x,
        y: 0,
        width: 1,
        height: 1,
    };
    let changed = frame(PixelFormat::Gray8, &[255; 32]);
    stream
        .present(
            id,
            changed,
            Damage::Rectangles(&[pixel(31), pixel(1), pixel(0)]),
        )
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        concat!(
            "\x1b_Ga=f,i=1,r=1,X=1,x=0,y=0,f=24,s=2,v=1,q=2,m=0;////////\x1b\\",
            "\x1b_Ga=f,i=1,r=1,X=1,x=31,y=0,f=24,s=1,v=1,q=2,m=0;////\x1b\\"
        )
        .as_bytes()
    );
    drain(&mut stream);
    let scattered = [4, 6, 8, 10, 12].map(pixel);
    stream
        .present(id, changed, Damage::Rectangles(&scattered))
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let mut expected = [[0_u8; 3]; 32];
    for i in [0, 1, 31, 4, 6, 8, 10, 12] {
        *expected.get_mut(i).unwrap() = [255; 3];
    }
    let full = format!(
        "\x1b_Ga=t,f=24,s=32,v=1,i=1,q=2,m=0;{}\x1b\\{FIRST_PUT}",
        STANDARD.encode(expected.as_flattened())
    );
    assert_eq!(stream.pending_bytes(), full.as_bytes());
    drain(&mut stream);
    assert_eq!(stream.statistics().full_updates, 2);
    assert_eq!(stream.statistics().partial_updates, 1);
}

#[test]
fn invalidation_after_submission_promotes_waiting_edit_to_full_upload() {
    let (mut stream, id) = setup(None);
    encode(&mut stream, id, frame(PixelFormat::Gray8, &[0; 32])).unwrap();
    let pixel = PixelRect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    stream
        .submit(
            id,
            frame(PixelFormat::Gray8, &[255; 32]),
            Damage::Rectangles(&[pixel]),
            Backpressure::KeepLatest,
        )
        .unwrap();
    stream.invalidate_all();
    drain(&mut stream);
    next(&mut stream);
    assert!(
        stream
            .pending_bytes()
            .starts_with(b"\x1b_Ga=t,f=24,s=32,v=1,i=1,q=2,m=0;////AAAA"),
        "recovery preserves explicit source edits"
    );
    assert!(
        stream.pending_bytes().ends_with(FIRST_PUT.as_bytes()),
        "recovery restores the placement"
    );
}
