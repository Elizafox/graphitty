//! Decode cursor-positioned SIXEL transfers with fresh registers per string.
use super::CELL;
use graphitty::{CellMetrics, PixelRect};
use std::collections::BTreeMap;

pub(super) type Image = BTreeMap<(usize, usize), [usize; 3]>;

fn number(data: &mut std::iter::Peekable<std::str::Bytes<'_>>) -> usize {
    let mut n = 0_usize;
    assert!(
        data.peek().is_some_and(u8::is_ascii_digit),
        "expected SIXEL number"
    );
    while let Some(digit) = data.next_if(u8::is_ascii_digit) {
        n = n
            .strict_mul(10)
            .strict_add(usize::from(digit.strict_sub(b'0')));
    }
    n
}

pub(super) fn paint(bytes: &[u8], screen: &mut Image) -> Vec<PixelRect> {
    paint_with_cell(bytes, screen, CELL)
}

pub(super) fn paint_with_cell(
    bytes: &[u8],
    screen: &mut Image,
    cell: CellMetrics,
) -> Vec<PixelRect> {
    let mut rects = Vec::new();
    for command in std::str::from_utf8(bytes)
        .unwrap()
        .split_terminator("\x1b\\")
    {
        let (cursor, raster) = command
            .strip_prefix("\x1b[")
            .unwrap()
            .split_once("H\x1bP0;1;0q\"1;1;")
            .unwrap();
        let (row, col) = cursor.split_once(';').unwrap();
        let x0 = col
            .parse::<usize>()
            .unwrap()
            .strict_sub(3)
            .strict_mul(cell.width);
        let y0 = row
            .parse::<usize>()
            .unwrap()
            .strict_sub(2)
            .strict_mul(cell.height);
        let mut data = raster.bytes().peekable();
        let width = number(&mut data);
        assert_eq!(data.next(), Some(b';'));
        let height = number(&mut data);
        rects.push(PixelRect {
            x: x0,
            y: y0,
            width,
            height,
        });
        let mut palette = BTreeMap::new();
        let (mut x, mut y) = (0_usize, 0_usize);
        let mut selected = None;
        let mut painted = 0_usize;
        while let Some(c) = data.next() {
            match c {
                b'#' => {
                    let index = number(&mut data);
                    if data.next_if_eq(&b';').is_some() {
                        assert_eq!(number(&mut data), 2);
                        let rgb = std::array::from_fn(|_| {
                            assert_eq!(data.next(), Some(b';'));
                            number(&mut data)
                        });
                        // WezTerm defines the colour without selecting it.
                        palette.insert(index, rgb);
                    } else {
                        selected = Some(index);
                    }
                }
                b'$' => x = 0,
                b'-' => {
                    x = 0;
                    y = y.strict_add(6);
                }
                _ => {
                    let (n, glyph) = if c == b'!' {
                        (number(&mut data), data.next().unwrap())
                    } else {
                        (1, c)
                    };
                    assert!((b'?'..=b'~').contains(&glyph), "invalid SIXEL data");
                    let index = selected.expect("SIXEL data before register selection");
                    for _ in 0..n {
                        for bit in 0..6 {
                            if glyph.strict_sub(b'?') & (1 << bit) != 0 {
                                let line = y.strict_add(bit);
                                assert!(line < height && x < width, "pixel outside SIXEL bounds");
                                screen.insert(
                                    (x0.strict_add(x), y0.strict_add(line)),
                                    *palette.get(&index).unwrap(),
                                );
                                painted = painted.strict_add(1);
                            }
                        }
                        x = x.strict_add(1);
                    }
                }
            }
        }
        assert_eq!(painted, width.strict_mul(height));
    }
    rects
}
