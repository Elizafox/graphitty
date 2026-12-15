use super::ansi::{Colour, decode};
use graphitty::Backend;
use std::collections::BTreeMap;

// Decode the emitted glyphs independently of the encoder. The ordinal
// ranges skip masks already assigned to other Unicode characters.
pub(super) fn mask(mode: Backend, glyph: char) -> u8 {
    if glyph == ' ' {
        return 0;
    }
    if glyph == '█' {
        return 255;
    }
    let ordinal = |base: char, holes: &[u8]| {
        let offset = u32::from(glyph).strict_sub(u32::from(base));
        (1..=255)
            .filter(|i| !holes.contains(i))
            .nth(offset as usize)
            .unwrap()
    };
    match mode {
        Backend::Braille => {
            let dots = u32::from(glyph).strict_sub(0x2800);
            [0, 3, 1, 4, 2, 5, 6, 7]
                .into_iter()
                .enumerate()
                .fold(0, |mask, (i, bit)| {
                    if dots & (1 << bit) != 0 {
                        mask | (1 << i)
                    } else {
                        mask
                    }
                })
        }
        Backend::Sextants => match glyph {
            '▌' => 21,
            '▐' => 42,
            _ => ordinal('\u{1fb00}', &[21, 42]),
        },
        Backend::Octants if ('\u{1cd00}'..='\u{1cde5}').contains(&glyph) => ordinal(
            '\u{1cd00}',
            &[
                1, 2, 3, 5, 10, 15, 20, 40, 63, 64, 80, 85, 90, 95, 128, 160, 165, 170, 175, 192,
                240, 245, 250, 252,
            ],
        ),
        Backend::Octants | Backend::Quadrants => {
            let quadrants = match glyph {
                '▘' => 1,
                '▝' => 2,
                '▀' => 3,
                '▖' => 4,
                '▌' => 5,
                '▞' => 6,
                '▛' => 7,
                '▗' => 8,
                '▚' => 9,
                '▐' => 10,
                '▜' => 11,
                '▄' => 12,
                '▙' => 13,
                '▟' => 14,
                '\u{1cea8}' => return 1,
                '\u{1ceab}' => return 2,
                '\u{1fb82}' => return 3,
                '\u{1fbe6}' => return 20,
                '\u{1fbe7}' => return 40,
                '\u{1fb85}' => return 63,
                '\u{1cea3}' => return 64,
                '\u{1cea0}' => return 128,
                '▂' => return 192,
                '▆' => return 252,
                _ => unreachable!("unexpected {mode:?} glyph {glyph}"),
            };
            if mode == Backend::Quadrants {
                quadrants
            } else {
                let rows = (quadrants & 0b0011) | ((quadrants & 0b1100) << 2);
                rows | (rows << 2)
            }
        }
        _ => unreachable!("unexpected {mode:?} glyph {glyph}"),
    }
}

pub(super) fn paint(mode: Backend, bytes: &[u8], screen: &mut BTreeMap<(usize, usize), Colour>) {
    let (across, down) = mode.samples_per_cell().unwrap();
    decode(bytes, |column, row, glyph, fg, bg| {
        let left = column.strict_sub(3).strict_mul(across);
        let top = row.strict_sub(2).strict_mul(down);
        assert!(left < 64 && top < 34, "outside image at {left}, {top}");
        let bits = mask(mode, glyph);
        for dy in 0..down {
            let y = top.strict_add(dy);
            if y >= 34 {
                break;
            }
            for dx in 0..across {
                let bit = dy.strict_mul(across).strict_add(dx);
                let colour = if bits & (1 << bit) == 0 { bg } else { fg };
                screen.insert((left.strict_add(dx), y), colour.unwrap());
            }
        }
    });
}
