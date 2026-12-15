//! Interpret each half-block as a pair of terminal colours.
use super::ansi::{Colour, decode};
use std::collections::BTreeMap;

fn paint(bytes: &[u8], screen: &mut BTreeMap<(usize, usize), Colour>) {
    decode(bytes, |col, row, glyph, fg, bg| {
        let (top, bottom) = match glyph {
            '▀' => (fg, bg),
            '▄' => (bg, fg),
            '█' => (fg, fg),
            ' ' => (bg, bg),
            _ => unreachable!("unknown glyph {glyph}"),
        };
        // CUP uses one-based cells. The test surface starts at column 3, row 2.
        let x = col.strict_sub(3);
        let y = row.strict_sub(2).strict_mul(2);
        screen.insert((x, y), top.unwrap());
        screen.insert((x, y.strict_add(1)), bottom.unwrap());
    });
}

#[test]
fn partial_redraws_match_full_at_every_depth() {
    use graphitty::ColourDepth::{Colours16, Colours256, TrueColour};
    for depth in [Colours16, Colours256, TrueColour] {
        super::sequence::check(|| super::setup(depth, 64, 17), paint);
    }
}

#[test]
fn replacement_at_every_byte_boundary() {
    super::sequence::replacement(
        || super::setup(graphitty::ColourDepth::TrueColour, 64, 17),
        paint,
        72,
    );
}
