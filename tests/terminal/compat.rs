//! Generate the bytes inspected by the optional X11 compatibility checks.
use super::{area, configured, draw, rgb, visible};
use graphitty::{
    Alignment, Backend, CellMetrics, Damage, PixelRect, PlacementSupport, Scale, SurfaceStream,
};

// Check both orientations even when the encoder can use a complementary
// glyph with the foreground and background exchanged.
#[path = "../../src/text/glyph.rs"]
mod glyph;

fn glyphs() -> Vec<Vec<u8>> {
    [
        Backend::ColouredSpaces,
        Backend::HalfBlocks,
        Backend::Quadrants,
        Backend::Sextants,
        Backend::Octants,
        Backend::Braille,
    ]
    .into_iter()
    .map(|backend| {
        let (width, height) = backend.samples_per_cell().unwrap();
        let count = 1_usize << width.strict_mul(height);
        (0..count)
            .map(|mask| glyph::glyph(backend, u8::try_from(mask).unwrap()))
            .collect::<String>()
            .into_bytes()
    })
    .collect()
}

fn take(stream: &mut SurfaceStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    stream.write_to(&mut bytes).unwrap();
    bytes
}

fn graphics(backend: Backend, cell: CellMetrics, compressed: bool) -> Vec<Vec<u8>> {
    let placement = if backend == Backend::Kitty {
        PlacementSupport::PixelOffsets
    } else {
        PlacementSupport::Cells
    };
    let mut s = configured(backend, Some(cell), placement);
    if compressed {
        #[cfg(feature = "kitty-compression")]
        {
            let selected = s
                .backend()
                .unwrap()
                .with_kitty_compression(graphitty::Compression::Fast);
            s = SurfaceStream::with_backend(selected).unwrap();
        }
    }
    let first = s.add_surface(area(2, 3, 8, 4)).unwrap();
    let second = s.add_surface(area(12, 3, 3, 2)).unwrap();
    let (w, h) = (cell.width, cell.height);
    let width = w.strict_mul(8);
    let mut pixels = vec![[255, 0, 0]; width.strict_mul(h).strict_mul(4)];
    draw(&mut s, first, rgb(width, &pixels));
    let red = take(&mut s);
    draw(
        &mut s,
        second,
        rgb(
            w.strict_mul(3),
            &vec![[0, 0, 255]; w.strict_mul(h).strict_mul(6)],
        ),
    );
    let blue = take(&mut s);

    // A new colour in a single interior cell must leave both images intact.
    let patch = PixelRect {
        x: w,
        y: h,
        width: w,
        height: h,
    };
    for row in pixels.chunks_exact_mut(width).skip(h).take(h) {
        row.split_at_mut(w).1.split_at_mut(w).0.fill([0, 255, 0]);
    }
    s.present(first, rgb(width, &pixels), Damage::Rectangles(&[patch]))
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let edit = take(&mut s);
    assert_eq!(s.statistics().partial_updates, 1);
    if compressed {
        for packet in [&red, &blue, &edit] {
            assert!(packet.windows(5).any(|part| part == b",o=z,"));
        }
    }
    s.remove_surface(first).unwrap();
    let mut packets = vec![red, blue, edit, take(&mut s)];
    if backend == Backend::Kitty {
        let mut offset = area(2, 8, 3, 2);
        offset.scale = Scale::Native;
        offset.horizontal = Alignment::Start;
        offset.vertical = Alignment::Start;
        offset.offset.x = 2;
        offset.offset.y = 3;
        let id = s.add_surface(offset).unwrap();
        draw(
            &mut s,
            id,
            rgb(
                w.strict_mul(2),
                &vec![[255, 0, 0]; w.strict_mul(h).strict_mul(2)],
            ),
        );

        packets.push(take(&mut s));
    }

    packets
}

fn fixtures(cell: CellMetrics, compressed: bool) -> Vec<Vec<u8>> {
    let mut frames = vec![format!("{}x{}", cell.width, cell.height).into_bytes()];
    frames.extend(glyphs());
    frames.extend(graphics(Backend::Kitty, cell, compressed));
    frames.extend(graphics(Backend::Sixel, cell, false));
    frames
}

#[test]
fn checkpoint_packets() {
    for (width, height) in [(6, 13), (8, 18), (9, 20), (10, 22)] {
        let packets = fixtures(CellMetrics { width, height }, false);
        assert_eq!(packets.len(), 16);
        assert!(packets.iter().all(|p| !p.is_empty() && !p.contains(&0)));
    }
}

#[test]
#[ignore = "requires X11 and the selected terminal, ImageMagick and Pillow"]
fn matrix() {
    let profile = std::env::var("GRAPHITTY_TERMINAL").unwrap_or_else(|_| "xterm".into());
    let default = match profile.as_str() {
        "kitty" | "tmux-kitty" | "screen-kitty" => "9x20",
        "konsole" => "8x18",
        "wezterm" | "wezterm-sixel" | "ghostty" => "10x22",
        "xterm" | "xterm-fixed" | "xterm-shared" | "tmux-xterm" => "6x13",
        _ => panic!("unknown GRAPHITTY_TERMINAL {profile}"),
    };
    let size = std::env::var("GRAPHITTY_CELL").unwrap_or_else(|_| default.into());
    let (w, h) = size.split_once('x').unwrap();
    let cell = CellMetrics {
        width: w.parse().unwrap(),
        height: h.parse().unwrap(),
    };

    assert!((4..=128).contains(&cell.width) && (8..=256).contains(&cell.height));

    visible::replay("compat.py", &profile, &fixtures(cell, false));
}

#[cfg(feature = "kitty-compression")]
#[test]
#[ignore = "requires X11, Kitty, ImageMagick and Pillow"]
fn compressed_kitty() {
    let cell = CellMetrics {
        width: 9,
        height: 20,
    };
    visible::replay("compat.py", "kitty", &fixtures(cell, true));
}
