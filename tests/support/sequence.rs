//! Exercise each decoder against a fresh full redraw after every edit.
use graphitty::{Damage, FrameLayout, FrameView, PixelFormat, PixelRect, SurfaceId, SurfaceStream};
use std::collections::BTreeMap;
use std::fmt::Debug;

const LAYOUT: FrameLayout = FrameLayout {
    width: 64,
    height: 34,
    stride: 64 * 4,
    format: PixelFormat::Rgba8888,
};

type Image<T> = BTreeMap<(usize, usize), T>;

fn view(pixels: &[[u8; 4]]) -> FrameView<'_> {
    FrameView::new(LAYOUT, pixels.as_flattened(), None).unwrap()
}

fn encode(
    stream: &mut SurfaceStream,
    id: SurfaceId,
    pixels: &[[u8; 4]],
    damage: Damage<'_>,
) -> Vec<u8> {
    let frame = view(pixels);
    stream
        .present(id, frame, damage)
        .unwrap()
        .unwrap()
        .encode()
        .unwrap();
    let mut bytes = Vec::new();
    stream.write_to(&mut bytes).unwrap();
    bytes
}

pub(super) fn check<T: Debug + Eq>(
    setup: impl Fn() -> (SurfaceStream, SurfaceId),
    paint: impl Fn(&[u8], &mut Image<T>),
) {
    let (mut stream, id) = setup();
    // Exceed both palette capacities, including after the largest edit.
    let mut pixels: Vec<_> = (0..34u8)
        .flat_map(|y| (0..64u8).map(move |x| [x << 2, y << 2, x ^ y, 255]))
        .collect();
    let mut screen = Image::new();
    paint(&encode(&mut stream, id, &pixels, Damage::Full), &mut screen);
    assert_eq!(screen.len(), pixels.len());

    // Separate corners, adjacent halves, overlapping edits and a rectangle
    // large enough to span multiple Kitty chunks. Alternate explicit patches
    // with automatic comparisons against the complete application image.
    let rect = |x, y, width, height| PixelRect {
        x,
        y,
        width,
        height,
    };
    let steps = [
        (vec![rect(0, 0, 1, 1), rect(63, 33, 1, 1)], [255, 0, 0, 255]),
        (vec![rect(7, 6, 5, 1)], [255, 255, 255, 255]),
        (vec![rect(7, 7, 5, 1), rect(9, 7, 2, 3)], [10, 200, 30, 128]),
        (vec![rect(8, 6, 2, 3)], [123, 45, 67, 0]),
        (vec![rect(12, 5, 40, 21)], [255, 100, 10, 200]),
        (vec![rect(48, 23, 7, 9)], [0, 0, 255, 255]),
    ];
    for (step, (rects, colour)) in steps.iter().enumerate() {
        let (rows, _) = pixels.as_chunks_mut::<{ LAYOUT.width }>();
        for area in rects {
            for row in rows.iter_mut().skip(area.y).take(area.height) {
                let end = area.x.strict_add(area.width);
                row.get_mut(area.x..end).unwrap().fill(*colour);
            }
        }
        let bytes = if step.is_multiple_of(2) {
            // Bytes outside the named rectangles must be ignored.
            let patch = vec![*colour; pixels.len()];
            encode(&mut stream, id, &patch, Damage::Rectangles(rects))
        } else {
            encode(&mut stream, id, &pixels, Damage::Auto)
        };
        assert_eq!(
            stream.statistics().partial_updates,
            (step as u64).strict_add(1),
            "edit {step} must exercise the partial path"
        );
        paint(&bytes, &mut screen);
        let (mut fresh, other) = setup();
        let mut expected = Image::new();
        paint(
            &encode(&mut fresh, other, &pixels, Damage::Full),
            &mut expected,
        );
        assert_eq!(expected.len(), pixels.len());
        assert_eq!(screen.len(), expected.len());
        for (position, value) in expected {
            assert!(
                position.0 < LAYOUT.width && position.1 < LAYOUT.height,
                "full redraw outside the image at {position:?}"
            );
            assert_eq!(
                screen.get(&position),
                Some(&value),
                "edit {step} at {position:?}"
            );
        }
    }
}

// Compare real protocol bytes across every interruption of a small edit.
// The waiting image deliberately changes a pixel absent from the final image.
pub(super) fn replacement<T: Debug + Eq>(
    setup: impl Fn() -> (SurfaceStream, SurfaceId),
    paint: impl Fn(&[u8], &mut Image<T>),
    budget: usize,
) {
    use graphitty::{Backpressure::KeepLatest, Limits, ShutdownMode, SubmitOutcome};

    let base = vec![[0, 0, 0, 255]; LAYOUT.width * LAYOUT.height];
    let mut active = base.clone();
    *active.last_mut().unwrap() = [255; 4];
    let mut discarded = active.clone();
    *discarded.first_mut().unwrap() = [0, 255, 0, 255];
    let mut latest = active.clone();
    *latest.last_mut().unwrap() = [255, 0, 0, 255];

    let (mut reference, id) = setup();
    let baseline = encode(&mut reference, id, &base, Damage::Full);
    let first = encode(&mut reference, id, &active, Damage::Auto);
    let second = encode(&mut reference, id, &latest, Damage::Auto);
    let mut expected = Image::new();
    paint(
        &encode(&mut reference, id, &latest, Damage::Full),
        &mut expected,
    );
    let mut actual = Image::new();
    for bytes in [&baseline, &first, &second] {
        paint(bytes, &mut actual);
    }
    assert_eq!(actual, expected);

    let preserved = [first.as_slice(), second.as_slice()].concat();
    for split in 0..=first.len() {
        for mode in [ShutdownMode::Preserve, ShutdownMode::Detach] {
            let (mut stream, id) = setup();
            assert_eq!(encode(&mut stream, id, &base, Damage::Full), baseline);
            stream
                .set_limits(Limits {
                    max_output_bytes: budget,
                    ..stream.limits()
                })
                .unwrap();
            assert!(
                stream
                    .present(id, view(&base), Damage::Auto)
                    .unwrap()
                    .is_none(),
                "a valid unchanged frame must not schedule work"
            );
            assert_eq!(stream.pending_bytes(), b"");
            stream
                .present(id, view(&active), Damage::Auto)
                .unwrap()
                .unwrap()
                .encode()
                .unwrap();
            let mut wire = stream.pending_bytes().split_at(split).0.to_vec();
            stream.advance(split).unwrap();
            for (pixels, outcome) in [
                (&discarded, SubmitOutcome::Queued),
                (&latest, SubmitOutcome::Replaced),
            ] {
                assert_eq!(
                    stream
                        .submit(id, view(pixels), Damage::Auto, KeepLatest)
                        .unwrap(),
                    outcome
                );
            }
            assert_eq!(stream.pending_bytes(), first.split_at(split).1);
            let mut shutdown = stream.shutdown(mode);
            shutdown.write_to(&mut wire).unwrap();
            let (expected, updates) = if mode == ShutdownMode::Preserve {
                (preserved.as_slice(), 2_u64)
            } else if split == 0 {
                (&[][..], 0)
            } else {
                (first.as_slice(), 1)
            };
            assert_eq!(wire, expected, "{mode:?} at split {split}");
            assert_eq!(shutdown.statistics().partial_updates, updates);
            assert_eq!(shutdown.statistics().dropped, 3_u64.strict_sub(updates));
            assert_eq!(shutdown.working_bytes(), 0);
        }
    }
}
