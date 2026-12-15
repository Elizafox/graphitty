use crate::{ColourDepth, EncodeError, FrameView, quantize};

type Rgb = [u8; 3];

enum Mapping {
    Indexed,
    Exact(usize),
    Reduced(ColourDepth),
}

pub(super) struct Palette {
    colours: [Rgb; 256],
    mapping: Mapping,
    background: Rgb,
}

impl Palette {
    pub(super) fn new(
        frame: FrameView<'_>,
        depth: ColourDepth,
        background: Rgb,
    ) -> Result<Self, EncodeError> {
        let capacity = if depth == ColourDepth::Colours16 {
            16
        } else {
            256
        };
        let mut colours = [[0; 3]; 256];
        if frame
            .palette()
            .is_some_and(|entries| entries.len() <= capacity)
        {
            return Ok(Self {
                colours,
                mapping: Mapping::Indexed,
                background,
            });
        }

        // Keep small palettes 1:1, even for direct-colour frames. Bound the
        // search table, and stop scanning as soon as quantisation is required.
        let mut count = 0;
        for y in 0..frame.layout().height {
            for x in 0..frame.layout().width {
                let rgb = frame
                    .pixel_over(x, y, background)
                    .ok_or(EncodeError::UnsupportedPlacement)?;
                if let Err(at) = colours.split_at(count).0.binary_search(&rgb) {
                    if count == capacity {
                        return Ok(Self {
                            colours,
                            mapping: Mapping::Reduced(depth),
                            background,
                        });
                    }

                    let tail = colours.split_at_mut(at).1;
                    tail.split_at_mut(count.strict_sub(at).strict_add(1))
                        .0
                        .rotate_right(1);
                    *tail.first_mut().ok_or(EncodeError::UnsupportedPlacement)? = rgb;

                    count = count.strict_add(1);
                }
            }
        }

        Ok(Self {
            colours,
            mapping: Mapping::Exact(count),
            background,
        })
    }

    pub(super) const fn reduced(&self) -> bool {
        matches!(self.mapping, Mapping::Reduced(_))
    }

    pub(super) fn sample(
        &mut self,
        frame: FrameView<'_>,
        x: usize,
        y: usize,
    ) -> Result<u8, EncodeError> {
        let rgb = frame
            .pixel_over(x, y, self.background)
            .ok_or(EncodeError::UnsupportedPlacement)?;
        let (index, colour) = match self.mapping {
            Mapping::Indexed => {
                let index = frame
                    .rows()
                    .nth(y)
                    .and_then(|row| row.get(x))
                    .ok_or(EncodeError::UnsupportedPlacement)?;
                (*index, rgb)
            }
            Mapping::Exact(count) => {
                let index = self
                    .colours
                    .split_at(count)
                    .0
                    .binary_search(&rgb)
                    .map_err(|_| EncodeError::UnsupportedPlacement)?;
                return u8::try_from(index).map_err(|_| EncodeError::UnsupportedPlacement);
            }
            Mapping::Reduced(ColourDepth::Colours16) => quantize::index16(rgb),
            Mapping::Reduced(_) => quantize::index256(rgb),
        };

        *self
            .colours
            .get_mut(usize::from(index))
            .ok_or(EncodeError::UnsupportedPlacement)? = colour;

        Ok(index)
    }

    pub(super) fn percentages(&self, index: u8) -> Result<[u16; 3], EncodeError> {
        let rgb = self
            .colours
            .get(usize::from(index))
            .ok_or(EncodeError::UnsupportedPlacement)?;

        Ok(rgb.map(|v| u16::from(v).strict_mul(100).strict_add(127) / 255))
    }
}
