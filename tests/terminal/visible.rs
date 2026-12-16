//! Produce checkpoints for the terminal-side screenshot assertions.
use super::{area, draw, rgb, stream};
use graphitty::{Backend, Backpressure, ShutdownMode, SurfaceStream};
use std::io::Write;
use std::process::{Command, Stdio};

// Interrupt a command after ESC. The host may queue work at this point,
// but must not insert a screenshot marker until the transfer is complete.
fn start(s: &mut SurfaceStream) -> Vec<u8> {
    let prefix = s.pending_bytes().split_at(1).0.to_vec();
    s.advance(1).unwrap();
    prefix
}

fn check(backend: Backend) {
    let mut s = stream(backend);
    let first = s.add_surface(area(3, 3, 8, 4)).unwrap();
    let second = s.add_surface(area(12, 3, 4, 4)).unwrap();
    // Downsample solid images. Magnifying a single texel in Kitty blends
    // it with the transparent texture border.
    let green_pixels = vec![[0, 255, 0]; 160 * 160];
    let green = rgb(160, &green_pixels);
    draw(&mut s, first, rgb(160, &vec![[255, 0, 0]; 160 * 160]));
    let mut placed = start(&mut s);
    s.submit(
        second,
        green,
        graphitty::Damage::Auto,
        Backpressure::KeepLatest,
    )
    .unwrap();
    s.write_to(&mut placed).unwrap();

    s.next_presentation().unwrap().unwrap().encode().unwrap();
    let mut pair = start(&mut s);
    s.reconfigure_surface(first, area(3, 3, 6, 3)).unwrap();
    s.write_to(&mut pair).unwrap();

    s.next_presentation().unwrap().unwrap().encode().unwrap();
    let mut resized = start(&mut s);
    s.reconfigure_surface(first, area(5, 9, 6, 3)).unwrap();
    s.write_to(&mut resized).unwrap();

    s.next_presentation().unwrap().unwrap().encode().unwrap();
    let mut moved = Vec::new();
    s.write_to(&mut moved).unwrap();

    // Simulate another terminal client erasing the second surface.
    let erased = if backend == Backend::Kitty {
        b"\x1b_Ga=d,d=I,i=2,q=2\x1b\\".to_vec()
    } else {
        (4..=7)
            .flat_map(|row| format!("\x1b[{row};13H    ").into_bytes())
            .collect()
    };
    s.invalidate_surface(second).unwrap();
    draw(&mut s, second, green);
    let mut repaired = Vec::new();
    s.write_to(&mut repaired).unwrap();

    s.remove_surface(second).unwrap();
    let mut removed = Vec::new();
    s.write_to(&mut removed).unwrap();

    let replacement = s.add_surface(area(12, 3, 4, 4)).unwrap();
    draw(&mut s, replacement, green);
    let mut replaced = Vec::new();
    s.write_to(&mut replaced).unwrap();

    draw(&mut s, first, rgb(1, &[[0, 0, 255]]));
    let mut cleared = start(&mut s);
    s.shutdown(ShutdownMode::Clear)
        .write_to(&mut cleared)
        .unwrap();

    replay(
        "visible.py",
        &format!("{backend:?}"),
        &[
            placed, pair, resized, moved, erased, repaired, removed, replaced, cleared,
        ],
    );
}

pub(super) fn replay(script: &str, name: &str, frames: &[Vec<u8>]) {
    // Each backend emits only text and seven-bit control sequences, so NUL
    // separates checkpoints without changing the bytes delivered to the PTY.
    let mut child = Command::new("python3")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .arg(format!("tests/terminal/{script}"))
        .arg(name)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for frame in frames {
        assert!(!frame.contains(&0), "unexpected NUL in encoded transfer");
        input.write_all(frame).unwrap();
        input.write_all(&[0]).unwrap();
    }
    drop(input);
    assert!(
        child.wait().unwrap().success(),
        "{script} {name} checks failed"
    );
}

#[test]
#[ignore = "requires X11, xterm, ImageMagick and Pillow"]
fn half_blocks() {
    check(Backend::HalfBlocks);
}

#[test]
#[ignore = "requires X11, SIXEL-enabled xterm, ImageMagick and Pillow"]
fn sixel() {
    check(Backend::Sixel);
}

#[test]
#[ignore = "requires X11, Kitty, ImageMagick and Pillow"]
fn kitty() {
    check(Backend::Kitty);
}
