//! Frame layout validation, decoding and compositing.
use graphitty::{FrameError, FrameLayout, FrameView, Framebuffer, PixelFormat, PixelFormat::*};

fn layout(format: PixelFormat, width: usize, height: usize, stride: usize) -> FrameLayout {
    FrameLayout {
        format,
        width,
        height,
        stride,
    }
}

#[test]
fn decodes_channels_in_wire_order() {
    for (format, bytes, expected) in [
        (Rgb888, &[1, 2, 3][..], [1, 2, 3, 255]),
        (Rgba8888, &[1, 2, 3, 4], [1, 2, 3, 4]),
        (Bgra8888, &[3, 2, 1, 4], [1, 2, 3, 4]),
        (Gray8, &[42], [42, 42, 42, 255]),
        (Rgb565, &[0x00, 0xf8], [255, 0, 0, 255]),
        (Rgb565, &[0xff, 0xff], [255; 4]),
        (Rgb565, &[0x08, 0x84], [132, 130, 66, 255]),
    ] {
        let spec = layout(format, 1, 1, bytes.len());
        let frame = FrameView::new(spec, bytes, None).unwrap();
        assert_eq!(frame.pixel(0, 0), Some(expected), "{format:?}");
    }
}

#[test]
fn active_rows_ignore_padding_and_trailing_storage() {
    let spec = layout(Rgb888, 2, 2, 7);
    let mut bytes: Vec<u8> = (0..13).collect();
    for extra in [0, 1, 20] {
        bytes.resize(13 + extra, 255);
        let owned = Framebuffer::new(spec, bytes.clone(), None).unwrap();
        for frame in [owned.view(), FrameView::new(spec, &bytes, None).unwrap()] {
            assert_eq!(frame.layout(), spec);
            assert_eq!(
                frame.rows().collect::<Vec<_>>(),
                [&bytes[..6], &bytes[7..13]]
            );
            assert_eq!(frame.pixel(1, 1), Some([10, 11, 12, 255]));
            assert_eq!(frame.pixel(2, 0), None);
            assert_eq!(frame.pixel(0, 2), None);
            assert_eq!(frame.pixel_over(usize::MAX, usize::MAX, [0; 3]), None);
        }
    }
}

#[test]
fn indexed_alpha_and_padding() {
    let spec = layout(Indexed8, 2, 2, 3);
    let bytes = [0, 1, 255, 2, 0];
    let palette = [[10, 20, 30, 0], [255, 255, 255, 128], [0, 0, 0, 255]];
    let owned = Framebuffer::new(spec, bytes.to_vec(), Some(palette.to_vec())).unwrap();
    for frame in [
        owned.view(),
        FrameView::new(spec, &bytes, Some(&palette)).unwrap(),
    ] {
        assert_eq!(frame.palette(), Some(palette.as_slice()));
        assert_eq!(frame.pixel(0, 0), Some(palette[0]));
        let bg = [0, 2, 255];
        assert_eq!(frame.pixel_over(0, 0, bg), Some(bg));
        assert_eq!(frame.pixel_over(1, 0, bg), Some([128, 129, 255]));
        assert_eq!(frame.pixel_over(0, 1, bg), Some([0; 3]));
    }
}

#[test]
fn rejects_invalid_layouts_before_addressing_pixels() {
    use FrameError::*;
    for (spec, error) in [
        (layout(Gray8, 0, 1, 0), EmptyFrame),
        (layout(Gray8, 1, 0, 1), EmptyFrame),
        (layout(Rgb888, 2, 1, 5), StrideTooSmall),
        (layout(Rgb888, 1, 2, 4), StorageTooShort),
        (layout(Rgba8888, usize::MAX, 1, usize::MAX), SizeOverflow),
        (layout(Gray8, 1, 3, usize::MAX), SizeOverflow),
        (layout(Gray8, 1, 2, usize::MAX), SizeOverflow),
    ] {
        assert_eq!(FrameView::new(spec, &[0; 6], None).unwrap_err(), error);
        assert_eq!(Framebuffer::new(spec, vec![0; 6], None).unwrap_err(), error);
    }
}

#[test]
fn validates_palette_and_only_active_indices() {
    use FrameError::*;
    let spec = layout(Indexed8, 2, 2, 3);
    let bytes = [0, 0, 255, 0, 1];
    let entries = [[42; 4]; 257];
    for (palette, error) in [
        (None, MissingPalette),
        (Some(&entries[..0]), InvalidPaletteLength),
        (Some(&entries[..]), InvalidPaletteLength),
        (
            Some(&entries[..1]),
            InvalidIndex {
                x: 1,
                y: 1,
                index: 1,
            },
        ),
    ] {
        assert_eq!(FrameView::new(spec, &bytes, palette).unwrap_err(), error);
        assert_eq!(
            Framebuffer::new(spec, bytes.to_vec(), palette.map(<[_]>::to_vec)).unwrap_err(),
            error
        );
    }
    assert_eq!(
        FrameView::new(
            FrameLayout {
                format: Gray8,
                ..spec
            },
            &bytes,
            Some(&entries[..1])
        )
        .unwrap_err(),
        UnexpectedPalette
    );
    let frame = FrameView::new(spec, &[255; 5], Some(&entries[..256])).unwrap();
    assert_eq!(frame.pixel(1, 1), Some([42; 4]));
}
