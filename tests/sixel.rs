//! SIXEL raster and transfer tests through the presentation API.
#[path = "sixel/confinement.rs"]
mod confinement;
#[path = "sixel/partial.rs"]
mod partial;
mod support;
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth, Confinement,
    Damage, EncodeError, FrameLayout, FrameView, LimitError, Limits, PixelFormat, PlacementSupport,
    Scale, Surface, SurfaceId, SurfaceStream,
};
use std::io::ErrorKind;

fn setup(width: usize, height: usize, depth: ColourDepth) -> (SurfaceStream, SurfaceId) {
    let reports = Capabilities {
        cell_metrics: Some(CellMetrics { width, height }),
        sixel: Some(BackendCapabilities {
            colour_depth: depth,
            placement: PlacementSupport::PixelOffsets,
            partial_updates: false,
            cleanup: false,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let mut stream =
        SurfaceStream::with_backend(reports.select(Backend::Sixel, &[]).unwrap()).unwrap();
    let id = stream
        .add_surface(Surface::new(
            CellRect {
                column: 2,
                row: 1,
                columns: 1,
                rows: 1,
            },
            Scale::Stretch,
        ))
        .unwrap();
    (stream, id)
}

fn encode(
    stream: &mut SurfaceStream,
    id: SurfaceId,
    frame: FrameView<'_>,
) -> Result<(), EncodeError> {
    stream
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .encode()
}

fn row(format: PixelFormat, bytes: &[u8]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width: bytes.len().strict_div(format.bytes_per_pixel()),
            height: 1,
            stride: bytes.len(),
            format,
        },
        bytes,
        None,
    )
    .unwrap()
}

#[test]
fn indexed_planes_put_the_top_row_in_bit_zero_and_ignore_padding_and_unused_registers() {
    let (mut stream, id) = setup(2, 7, ColourDepth::Colours16);
    let layout = FrameLayout {
        width: 2,
        height: 7,
        stride: 3,
        format: PixelFormat::Indexed8,
    };
    let palette = [[255, 0, 0, 255], [1, 2, 3, 4], [0, 0, 255, 128]];
    let pixels = [
        0, 2, 99, 2, 0, 99, 0, 2, 99, 2, 0, 99, 0, 2, 99, 2, 0, 99, 2, 2,
    ];
    let image = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    encode(&mut stream, id, image).unwrap();
    // Masks 010101 and 101010 are 'T' and 'i'. Only bit zero is
    // painted in the seventh row, with no trailing graphics newline.
    let expected = b"\x1b[2;3H\x1bP0;1;0q\"1;1;2;7#0;2;100;0;0#0Ti$#2;2;0;0;50#2iT-#2@@\x1b\\";
    assert_eq!(stream.pending_bytes(), expected);
    let mut writer = support::Writer::default();
    writer
        .steps
        .extend([Ok(2), Ok(23), Err(ErrorKind::WouldBlock.into())]);
    assert_eq!(
        stream.write_to(&mut writer).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert_eq!(stream.statistics().transmitted, 0);
    stream.write_to(&mut writer).unwrap();
    assert_eq!(writer.received, expected);
    assert_eq!(stream.statistics().commands, 2);
    assert_eq!(stream.statistics().full_updates, 1);
    assert!(
        stream.present(id, image, Damage::Auto).unwrap().is_none(),
        "unchanged frame should be skipped"
    );

    // Reuse the indexed frame. Only translucent blue picks up the green background.
    let mut surface = *stream.surface(id).unwrap();
    surface.background = [0, 255, 0];
    stream.reconfigure_surface(id, surface).unwrap();
    let repaint = stream.next_presentation().unwrap().unwrap();
    assert_eq!(repaint.damage(), Damage::Full);
    repaint.encode().unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[2;3H\x1bP0;1;0q\"1;1;2;7#0;2;100;0;0#0Ti$#2;2;0;50;50#2iT-#2@@\x1b\\"
    );
}

#[test]
fn stretched_runs_split_at_255_and_skip_blank_prefixes() {
    let (mut stream, id) = setup(520, 6, ColourDepth::TrueColour);
    encode(
        &mut stream,
        id,
        row(PixelFormat::Rgb888, &[255, 0, 0, 0, 0, 255]),
    )
    .unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[2;3H\x1bP0;1;0q\"1;1;520;6#0;2;0;0;100#0!255?!5?!255~!5~$#1;2;100;0;0#1!255~!5~\x1b\\"
    );
}

#[test]
fn direct_formats_composite_and_round_to_rgb_percentages() {
    for (format, bytes, colour) in [
        (PixelFormat::Gray8, &[128][..], "50;50;50"),
        (PixelFormat::Rgb565, &[0, 248], "100;0;0"),
        (PixelFormat::Rgba8888, &[255, 128, 0, 128], "50;25;0"),
        (PixelFormat::Bgra8888, &[0, 128, 255, 128], "50;25;0"),
    ] {
        let (mut stream, id) = setup(1, 1, ColourDepth::Colours16);
        encode(&mut stream, id, row(format, bytes)).unwrap();
        assert_eq!(
            stream.pending_bytes(),
            format!("\x1b[2;3H\x1bP0;1;0q\"1;1;1;1#0;2;{colour}#0@\x1b\\").as_bytes()
        );
    }
}

#[test]
fn excess_colours_quantize_deterministically_at_both_depths() {
    let pixels: Vec<_> = (0..=255_u8)
        .map(|v| [v, 0, 0])
        .chain([[255, 255, 255]])
        .collect();
    let image = row(PixelFormat::Rgb888, pixels.as_flattened());
    for (depth, expected) in [
        (
            ColourDepth::Colours16,
            "#0;2;0;0;0#0!65@$#1;2;50;0;0#1!65?!127@$#9;2;100;0;0#9!192?!64@$#15;2;100;100;100#15!255??@",
        ),
        (ColourDepth::Colours256, "#16;2;0;0;0#16"),
    ] {
        let (mut stream, id) = setup(257, 1, depth);
        encode(&mut stream, id, image).unwrap();
        let first = stream.pending_bytes().to_vec();
        let text = std::str::from_utf8(&first).unwrap();
        assert!(text.contains(expected), "unexpected quantization {text:?}");
        if depth == ColourDepth::Colours256 {
            assert!(
                text.contains("#196;2;100;0;0#196!235?!21@"),
                "missing red cube endpoint"
            );
            assert!(
                text.ends_with("#231;2;100;100;100#231!255??@\x1b\\")
                    || text.contains("#231;2;100;100;100#231!255??@$"),
                "missing white cube endpoint"
            );
        }
        stream.advance(first.len()).unwrap();
        stream
            .present(id, image, Damage::Full)
            .unwrap()
            .unwrap()
            .encode()
            .unwrap();
        assert_eq!(stream.pending_bytes(), first);
    }
}

#[test]
fn scratch_and_complete_transfer_must_fit_before_queueing() {
    let (mut stream, id) = setup(4, 6, ColourDepth::Colours256);
    let image = row(PixelFormat::Gray8, &[0]);
    let size = b"\x1b[2;3H\x1bP0;1;0q\"1;1;4;6#0;2;0;0;0#0!4~\x1b\\".len();
    let total = stream
        .working_bytes()
        .strict_add(1)
        .strict_add(24)
        .strict_add(size);
    for (output, working, error) in [
        (size.strict_sub(1), total, LimitError::OutputBytes),
        (size, total.strict_sub(1), LimitError::WorkingBytes),
    ] {
        stream
            .set_limits(Limits {
                max_output_bytes: output,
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
    encode(&mut stream, id, image).unwrap();
    assert_eq!(stream.pending_bytes().len(), size);
    assert_eq!(stream.working_bytes(), total.strict_sub(24));
}

#[test]
fn sparse_indexed_palette_is_remapped_to_fit_sixteen_registers() {
    let (mut stream, id) = setup(2, 1, ColourDepth::Colours16);
    let mut palette = [[0, 0, 0, 255]; 256];
    palette[255] = [255, 128, 0, 255];
    let image = FrameView::new(
        FrameLayout {
            width: 2,
            height: 1,
            stride: 2,
            format: PixelFormat::Indexed8,
        },
        &[255, 50],
        Some(&palette),
    )
    .unwrap();
    encode(&mut stream, id, image).unwrap();
    assert_eq!(
        stream.pending_bytes(),
        b"\x1b[2;3H\x1bP0;1;0q\"1;1;2;1#0;2;0;0;0#0?@$#1;2;100;50;0#1@\x1b\\"
    );
}

#[test]
fn subcell_reconfiguration_is_rejected_before_replacing_a_valid_image() {
    let (mut stream, id) = setup(8, 16, ColourDepth::Colours256);
    let original = *stream.surface(id).unwrap();
    let mut inset = original;
    inset.offset.x = 1;
    let image = row(PixelFormat::Gray8, &[50]);
    stream.reconfigure_surface(id, inset).unwrap();
    assert_eq!(
        encode(&mut stream, id, image),
        Err(EncodeError::UnsupportedPlacement)
    );
    assert_eq!(stream.pending_bytes(), b"");
    stream.reconfigure_surface(id, original).unwrap();
    encode(&mut stream, id, image).unwrap();
    stream.advance(stream.pending_bytes().len()).unwrap();
    assert_eq!(
        stream.reconfigure_surface(id, inset),
        Err(graphitty::SurfaceError::UnsupportedPlacement)
    );
    assert_eq!(stream.surface(id), Ok(&original));
    assert_eq!(stream.waiting_count(), 0);
}
