//! Interpret cursor positioning and text colours in a single transfer.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Colour {
    Index(u8),
    Rgb([u8; 3]),
}

#[derive(Default)]
struct Attributes {
    fg: Option<Colour>,
    bg: Option<Colour>,
}

impl Attributes {
    fn apply(&mut self, params: &str) {
        let mut codes = params.split(';').map(|p| p.parse::<u8>().unwrap());
        while let Some(code) = codes.next() {
            match code {
                0 => *self = Self::default(),
                30..=37 => self.fg = Some(Colour::Index(code.strict_sub(30))),
                40..=47 => self.bg = Some(Colour::Index(code.strict_sub(40))),
                90..=97 => self.fg = Some(Colour::Index(code.strict_sub(90).strict_add(8))),
                100..=107 => self.bg = Some(Colour::Index(code.strict_sub(100).strict_add(8))),
                38 | 48 => {
                    let mode = codes.next().unwrap();
                    let colour = if mode == 2 {
                        Colour::Rgb(std::array::from_fn(|_| codes.next().unwrap()))
                    } else {
                        assert_eq!(mode, 5);
                        Colour::Index(codes.next().unwrap())
                    };
                    if code == 38 {
                        self.fg = Some(colour);
                    } else {
                        self.bg = Some(colour);
                    }
                }
                _ => unreachable!("unexpected SGR {code}"),
            }
        }
    }
}

pub(super) fn decode(
    bytes: &[u8],
    mut draw: impl FnMut(usize, usize, char, Option<Colour>, Option<Colour>),
) {
    let mut attrs = Attributes::default();
    let (mut col, mut row) = (0usize, 0usize);
    let mut text = str::from_utf8(bytes).unwrap();
    while !text.is_empty() {
        if let Some(csi) = text.strip_prefix("\x1b[") {
            let (params, rest) = csi.split_at(csi.find(['H', 'G', 'm']).unwrap());
            let (command, tail) = rest.split_at(1);
            match command {
                "H" => {
                    let (y, x) = params.split_once(';').unwrap();
                    row = y.parse().unwrap();
                    col = x.parse().unwrap();
                }
                "G" => col = params.parse().unwrap(),
                "m" => attrs.apply(params),
                _ => unreachable!(),
            }
            text = tail;
            continue;
        }
        let glyph = text.chars().next().unwrap();
        draw(col, row, glyph, attrs.fg, attrs.bg);
        col = col.strict_add(1);
        text = text.strip_prefix(glyph).unwrap();
    }
}
