//! Masks start at the top left and run across each row, low bit first.

use crate::Backend;

const QUADRANTS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

// Unicode assigns consecutive code points in mask order, skipping shapes
// already encoded as other block elements.
const fn mosaics<const N: usize>(mut next: u32, existing: &[(usize, char)]) -> [char; N] {
    let mut glyphs = ['\0'; N];
    let mut i = 0;
    while i < existing.len() {
        let (mask, glyph) = existing[i];
        glyphs[mask] = glyph;
        i = i.strict_add(1);
    }

    i = 0;
    while i < N {
        if glyphs[i] == '\0' {
            let Some(glyph) = char::from_u32(next) else {
                unreachable!()
            };
            glyphs[i] = glyph;
            next = next.strict_add(1);
        }
        i = i.strict_add(1);
    }

    glyphs
}

const SEXTANTS: [char; 64] = mosaics(0x1fb00, &[(0, ' '), (0x15, '▌'), (0x2a, '▐'), (0x3f, '█')]);

const OCTANTS: [char; 256] = mosaics(
    0x1cd00,
    &[
        (0, ' '),
        (0x01, '\u{1cea8}'),
        (0x02, '\u{1ceab}'),
        (0x03, '\u{1fb82}'),
        (0x05, '▘'),
        (0x0a, '▝'),
        (0x0f, '▀'),
        (0x14, '\u{1fbe6}'),
        (0x28, '\u{1fbe7}'),
        (0x3f, '\u{1fb85}'),
        (0x40, '\u{1cea3}'),
        (0x50, '▖'),
        (0x55, '▌'),
        (0x5a, '▞'),
        (0x5f, '▛'),
        (0x80, '\u{1cea0}'),
        (0xa0, '▗'),
        (0xa5, '▚'),
        (0xaa, '▐'),
        (0xaf, '▜'),
        (0xc0, '▂'),
        (0xf0, '▄'),
        (0xf5, '▙'),
        (0xfa, '▟'),
        (0xfc, '▆'),
        (0xff, '█'),
    ],
);

// Braille numbers the dots down each column (1, 2, 3 and 4, 5, 6),
// then left to right on the last row (7, 8).
fn braille(mask: u8) -> char {
    let dots = (mask & 0xc1)
        | (mask & 0x02) << 2
        | (mask & 0x04) >> 1
        | (mask & 0x08) << 1
        | (mask & 0x10) >> 2
        | (mask & 0x20);
    let Some(glyph) = char::from_u32(0x2800 | u32::from(dots)) else {
        unreachable!("all eight-dot patterns have a Unicode code point")
    };

    glyph
}

pub(super) fn glyph(backend: Backend, mask: u8) -> char {
    let table: &[char] = match backend {
        Backend::HalfBlocks => &[' ', '▀', '▄', '█'],
        Backend::Quadrants => &QUADRANTS,
        Backend::Sextants => &SEXTANTS,
        Backend::Octants => &OCTANTS,
        Backend::Braille => return braille(mask),
        Backend::ColouredSpaces => return ' ',
        Backend::Kitty | Backend::Sixel => unreachable!("pixel graphics do not use text cells"),
    };

    // Complemented masks have their unused high bits set.
    let Some(&glyph) = table.get(usize::from(mask) & table.len().strict_sub(1)) else {
        unreachable!("mask has one bit per sample")
    };

    glyph
}
