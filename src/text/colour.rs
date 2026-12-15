use crate::{
    ColourDepth,
    quantize::{index16, index256},
};
use std::fmt::{self, Write};

type Rgb = [u8; 3];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Colour {
    Direct(Rgb),
    Indexed(u8),
    Ansi(u8),
}

impl Colour {
    pub(super) fn new(rgb: Rgb, depth: ColourDepth) -> Self {
        match depth {
            ColourDepth::TrueColour => Self::Direct(rgb),
            ColourDepth::Colours256 => Self::Indexed(index256(rgb).0),
            ColourDepth::Colours16 => Self::Ansi(index16(rgb).0),
        }
    }

    pub(super) fn parameters(self, out: &mut impl Write, foreground: bool) -> fmt::Result {
        let channel = if foreground { 38 } else { 48 };
        match self {
            Self::Direct([r, g, b]) => write!(out, "{channel};2;{r};{g};{b}"),
            Self::Indexed(index) => write!(out, "{channel};5;{index}"),
            Self::Ansi(index) => {
                let base: u8 = match (foreground, index >= 8) {
                    (true, false) => 30,
                    (false, false) => 40,
                    (true, true) => 90,
                    (false, true) => 100,
                };

                write!(out, "{}", base.strict_add(index % 8))
            }
        }
    }
}
