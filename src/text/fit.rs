//! Fit up to eight samples to the two colours available in a text cell.

use super::colour::Colour;
use crate::{Backend, ColourDepth, quantize::distance};

type Rgb = [u8; 3];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Cell {
    pub(super) mask: u8,
    pub(super) fg: Colour,
    pub(super) bg: Colour,
}

impl Cell {
    pub(super) fn new(
        backend: Backend,
        samples: &[Rgb],
        depth: ColourDepth,
        background: Rgb,
    ) -> Self {
        let (mut mask, mut fg, mut bg) = split(samples);
        if backend == Backend::Braille {
            // The gaps around the dots always show the background
            // Swapping colours and complementing a Braille glyph would alter the image.
            if fg == bg {
                mask = u8::MAX;
                bg = background;
            } else if distance(fg, background) < distance(bg, background) {
                mask = !mask;
                std::mem::swap(&mut fg, &mut bg);
            }
        }

        let fg = Colour::new(fg, depth);
        let bg = Colour::new(bg, depth);

        Self {
            mask: if fg == bg { 0 } else { mask },
            fg,
            bg,
        }
    }
}

// Solid fills, half-blocks, and two-colour sprites don't require a search.
fn split(samples: &[Rgb]) -> (u8, Rgb, Rgb) {
    let Some(&first) = samples.first() else {
        unreachable!("a cell contains at least one sample")
    };
    let mut second = first;
    let mut mask = 0;
    for (bit, &rgb) in samples.iter().enumerate() {
        if rgb == first {
            mask |= 1 << bit;
        } else if second == first {
            second = rgb;
        } else if rgb != second {
            return best_split(samples);
        }
    }

    (mask, first, second)
}

#[derive(Clone, Copy, Default)]
struct Group {
    count: u32,
    sum: [u32; 3],
}

impl Group {
    fn with(mut self, rgb: Rgb) -> Self {
        self.count = self.count.strict_add(1);
        for (sum, value) in self.sum.iter_mut().zip(rgb) {
            *sum = sum.strict_add(u32::from(value));
        }

        self
    }

    // The rounded mean minimises squared RGB error.
    // Drop the sum of squared samples (constant across splits) and maximise
    // 2 * mean * sum - n * mean^2.
    fn score(self) -> (u32, Rgb) {
        let mut score = 0_u32;
        let rgb = self.sum.map(|sum| {
            let mean = sum.strict_add(self.count / 2).strict_div(self.count);
            let gain = sum.strict_mul(2).strict_sub(self.count.strict_mul(mean));
            score = score.strict_add(mean.strict_mul(gain));
            let Ok(channel) = u8::try_from(mean) else {
                unreachable!("the mean of byte values fits in a byte")
            };
            channel
        });

        (score, rgb)
    }
}

fn best_split(samples: &[Rgb]) -> (u8, Rgb, Rgb) {
    // Complementary masks give the same fit.
    // Keep the first sample in the foreground, leaving at most
    // 127 nonempty splits to try.
    let full = u8::MAX >> 8_usize.strict_sub(samples.len());
    let mut best = (0, [0; 3], [0; 3]);
    let mut best_score = 0;
    for mask in (1..full).step_by(2) {
        let mut fg = Group::default();
        let mut bg = Group::default();
        for (bit, &rgb) in samples.iter().enumerate() {
            if mask & (1 << bit) != 0 {
                fg = fg.with(rgb);
            } else {
                bg = bg.with(rgb);
            }
        }

        let (a, foreground) = fg.score();
        let (b, background) = bg.score();
        let score = a.strict_add(b);
        if score > best_score {
            best_score = score;
            best = (mask, foreground, background);
        }
    }

    best
}
