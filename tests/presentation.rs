//! Presentation ownership, damage and per-surface baseline transitions.

use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement, Damage,
    FrameLayout, FrameView, Framebuffer, PixelFormat, PixelRect, Placement, PlacementSupport,
    PresentError, Scale, Surface, SurfaceError, SurfaceId, SurfaceStream,
};

fn stream(partial_updates: bool) -> SurfaceStream {
    let reports = Capabilities {
        half_blocks: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates,
            cleanup: true,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    SurfaceStream::with_backend(reports.select(Backend::HalfBlocks, &[]).unwrap()).unwrap()
}

fn add(output: &mut SurfaceStream, column: usize) -> SurfaceId {
    output
        .add_surface(Surface::new(
            CellRect {
                column,
                row: 2,
                columns: 1,
                rows: 1,
            },
            Scale::Stretch,
        ))
        .unwrap()
}

fn rect(x: usize, y: usize, width: usize, height: usize) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

fn gray(bytes: &[u8; 6]) -> FrameView<'_> {
    FrameView::new(
        FrameLayout {
            width: 3,
            height: 2,
            stride: 3,
            format: PixelFormat::Gray8,
        },
        bytes,
        None,
    )
    .unwrap()
}

#[test]
fn only_accepted_updates_advance_the_baseline() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let first = gray(&[1; 6]);
    let changed = gray(&[1, 2, 1, 3, 1, 1]);
    let initial = output
        .present(id, first, Damage::Rectangles(&[]))
        .unwrap()
        .unwrap();
    assert_eq!(initial.damage(), Damage::Full);
    initial.commit();
    assert!(output.present(id, first, Damage::Auto).unwrap().is_none());
    assert!(
        output
            .present(id, changed, Damage::Rectangles(&[]))
            .unwrap()
            .is_none()
    );

    let pending = output.present(id, changed, Damage::Auto).unwrap().unwrap();
    assert_eq!(pending.damage(), Damage::Rectangles(&[rect(0, 0, 2, 2)]));
    drop(pending);
    assert!(output.present(id, first, Damage::Auto).unwrap().is_none());
    output
        .present(id, changed, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    let redraw = output.present(id, changed, Damage::Full).unwrap().unwrap();
    assert_eq!(redraw.damage(), Damage::Full);
    redraw.commit();
    assert!(output.present(id, changed, Damage::Auto).unwrap().is_none());
}

#[test]
fn one_source_can_patch_different_regions_on_each_surface() {
    let mut output = stream(true);
    let left = add(&mut output, 0);
    let right = add(&mut output, 1);
    let original = gray(&[0; 6]);
    for id in [left, right] {
        output
            .present(id, original, Damage::Auto)
            .unwrap()
            .unwrap()
            .commit();
    }
    let shared = gray(&[1, 2, 3, 4, 5, 6]);
    for (id, area, expected) in [
        (left, rect(0, 0, 1, 2), [1, 0, 0, 4, 0, 0]),
        (right, rect(1, 1, 2, 1), [0, 0, 0, 0, 5, 6]),
    ] {
        let cells = output.surface(id).unwrap().cells;
        let update = output
            .present(id, shared, Damage::Rectangles(&[area]))
            .unwrap()
            .unwrap();
        assert_eq!(update.placement(), Placement::Cells(cells));
        assert_eq!(update.damage(), Damage::Rectangles(&[area]));
        assert!(update.frame().rows().eq(gray(&expected).rows()));
        update.commit();
        assert!(
            output
                .present(id, gray(&expected), Damage::Auto)
                .unwrap()
                .is_none()
        );
    }
    let update = output.present(left, shared, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(1, 0, 2, 2)]));
}

#[test]
fn updates_outlive_borrowed_pixels_palettes_and_damage() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let layout = FrameLayout {
        width: 3,
        height: 2,
        stride: 4,
        format: PixelFormat::Indexed8,
    };
    let initial = {
        let palette = vec![[0; 4], [42; 4]];
        let pixels = vec![0, 0, 0, 255, 0, 0, 0];
        let frame = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
        output.present(id, frame, Damage::Auto).unwrap().unwrap()
    };
    assert_eq!(initial.frame().layout().stride, 3);
    initial.commit();
    let update = {
        let owned = Framebuffer::new(
            layout,
            vec![1, 1, 1, 99, 1, 1, 1],
            Some(vec![[0; 4], [42; 4]]),
        )
        .unwrap();
        let damage = vec![rect(1, 0, 2, 2), rect(0, 1, 2, 1)];
        output
            .present(id, owned.view(), Damage::Rectangles(&damage))
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        update.damage(),
        Damage::Rectangles(&[rect(1, 0, 2, 2), rect(0, 1, 2, 1)])
    );
    assert_eq!(update.frame().pixel(0, 0), Some([0; 4]));
    assert_eq!(update.frame().pixel(2, 1), Some([42; 4]));
    update.commit();
    let palette = [[0; 4], [43; 4]];
    let frame = FrameView::new(layout, &[0, 1, 1, 99, 1, 1, 1], Some(&palette)).unwrap();
    let recoloured = output.present(id, frame, Damage::Auto).unwrap().unwrap();
    assert_eq!(recoloured.damage(), Damage::Full);
    assert_eq!(recoloured.frame().pixel(2, 1), Some([43; 4]));
}

#[test]
fn comparison_uses_whole_pixels_and_ignores_stride_and_padding() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let layout = FrameLayout {
        width: 2,
        height: 2,
        stride: 7,
        format: PixelFormat::Rgb888,
    };
    let initial = FrameView::new(layout, &[0; 13], None).unwrap();
    output
        .present(id, initial, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    let bytes = [0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0];
    let padded = FrameView::new(
        FrameLayout {
            stride: 8,
            ..layout
        },
        &bytes,
        None,
    )
    .unwrap();
    assert!(output.present(id, padded, Damage::Auto).unwrap().is_none());
    let changed = FrameView::new(layout, &[0, 0, 0, 0, 0, 0, 99, 0, 0, 0, 0, 0, 1], None).unwrap();
    let update = output.present(id, changed, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(1, 1, 1, 1)]));
    update.commit();
    let update = output
        .present(id, initial, Damage::Rectangles(&[rect(1, 1, 1, 1)]))
        .unwrap()
        .unwrap();
    assert_eq!(update.frame().pixel(1, 1), Some([0, 0, 0, 255]));
}

#[test]
fn full_only_backend_preserves_undamaged_pixels_and_skips_unchanged() {
    let mut output = stream(false);
    let id = add(&mut output, 0);
    output
        .present(id, gray(&[0; 6]), Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    let frame = gray(&[1; 6]);
    let partial = output
        .present(id, frame, Damage::Rectangles(&[rect(2, 1, 1, 1)]))
        .unwrap()
        .unwrap();
    assert_eq!(partial.damage(), Damage::Full);
    assert!(partial.frame().rows().eq(gray(&[0, 0, 0, 0, 0, 1]).rows()));
    partial.commit();
    let update = output.present(id, frame, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Full);
    update.commit();
    assert!(output.present(id, frame, Damage::Auto).unwrap().is_none());
}

#[test]
fn changed_dimensions_or_format_require_a_complete_image() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let frame = gray(&[0; 6]);
    output
        .present(id, frame, Damage::Full)
        .unwrap()
        .unwrap()
        .commit();
    let resized = FrameLayout {
        width: 2,
        height: 3,
        stride: 2,
        ..frame.layout()
    };
    let rgb = FrameLayout {
        format: PixelFormat::Rgb565,
        stride: 4,
        ..resized
    };
    for layout in [resized, rgb] {
        let current = FrameView::new(layout, &[0; 12], None).unwrap();
        let update = output
            .present(id, current, Damage::Rectangles(&[]))
            .unwrap()
            .unwrap();
        assert_eq!(update.damage(), Damage::Full);
        assert_eq!(update.frame().layout(), layout);
        update.commit();
    }
}

#[test]
fn rejects_invalid_damage_even_before_first_frame_and_preserves_state() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let foreign = add(&mut stream(true), 0);
    let frame = gray(&[0; 6]);
    assert_eq!(
        output.present(foreign, frame, Damage::Auto).unwrap_err(),
        PresentError::Surface(SurfaceError::UnknownSurface)
    );
    for area in [
        rect(0, 0, 0, 1),
        rect(0, 0, 1, 0),
        rect(2, 1, 2, 1),
        rect(0, 1, 1, 2),
        rect(usize::MAX, 0, 1, 1),
        rect(0, 1, 1, usize::MAX),
    ] {
        let damage = [rect(0, 0, 1, 1), area];
        assert_eq!(
            output
                .present(id, frame, Damage::Rectangles(&damage))
                .unwrap_err(),
            PresentError::InvalidRectangle(1)
        );
    }
    output
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    assert_eq!(
        output
            .present(id, gray(&[9; 6]), Damage::Rectangles(&[rect(1, 0, 3, 1)]))
            .unwrap_err(),
        PresentError::InvalidRectangle(0)
    );
    assert!(output.present(id, frame, Damage::Auto).unwrap().is_none());
}

#[test]
fn indexed_auto_tracks_used_colours_across_palette_changes() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let layout = FrameLayout {
        width: 3,
        height: 2,
        stride: 3,
        format: PixelFormat::Indexed8,
    };
    let pixels = [0, 0, 0, 0, 1, 0];
    let mut palette = [[0, 0, 0, 255], [255, 0, 0, 255], [0, 255, 0, 255]];
    let frame = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    output
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    palette[2] = [0, 0, 255, 255];
    let unused = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    assert!(output.present(id, unused, Damage::Auto).unwrap().is_none());
    palette[1] = [255; 4];
    let changed = FrameView::new(layout, &pixels, Some(&palette)).unwrap();
    let update = output.present(id, changed, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(1, 1, 1, 1)]));
    update.commit();
    assert!(output.present(id, changed, Damage::Auto).unwrap().is_none());
}

#[test]
fn adjacent_tile_edges_merge_and_fragmentation_respects_region_limit() {
    let mut output = stream(true);
    let id = add(&mut output, 0);
    let layout = FrameLayout {
        width: 17,
        height: 9,
        stride: 17,
        format: PixelFormat::Gray8,
    };
    let mut bytes = [0; 153];
    let frame = FrameView::new(layout, &bytes, None).unwrap();
    output
        .present(id, frame, Damage::Auto)
        .unwrap()
        .unwrap()
        .commit();
    for index in [126, 127, 143, 144] {
        bytes[index] = 1;
    }
    let changed = FrameView::new(layout, &bytes, None).unwrap();
    let update = output.present(id, changed, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Rectangles(&[rect(7, 7, 2, 2)]));
    update.commit();
    output
        .set_limits(graphitty::Limits {
            max_damage_rectangles: 1,
            ..output.limits()
        })
        .unwrap();
    bytes[0] = 1;
    bytes[152] = 1;
    let sparse = FrameView::new(layout, &bytes, None).unwrap();
    let update = output.present(id, sparse, Damage::Auto).unwrap().unwrap();
    assert_eq!(update.damage(), Damage::Full);
    update.commit();
    assert!(output.present(id, sparse, Damage::Auto).unwrap().is_none());
}
