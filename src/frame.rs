use std::fmt;

/// How [`FrameView`] reads the bytes of a source pixel.
///
/// Alpha is straight (unassociated), with 0 transparent and 255 opaque.
/// Formats without alpha are opaque. [`FrameView::pixel`] returns channels
/// in RGBA order, each in the range 0–255.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PixelFormat {
    /// Red, green, blue bytes.
    Rgb888,
    /// Red, green, blue, alpha bytes.
    Rgba8888,
    /// Blue, green, red, alpha bytes.
    Bgra8888,
    /// Little-endian word with red in bits 15–11, green in 10–5 and blue in 4–0.
    /// Channels are expanded to eight bits by repeating their high bits.
    Rgb565,
    /// One byte indexing a palette of 1–256 straight RGBA entries.
    Indexed8,
    /// One byte used for all three colour channels.
    Gray8,
}

impl PixelFormat {
    /// Number of consecutive bytes occupied by one source pixel.
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb888 => 3,
            Self::Rgba8888 | Self::Bgra8888 => 4,
            Self::Rgb565 => 2,
            Self::Indexed8 | Self::Gray8 => 1,
        }
    }
}

/// The dimensions, row stride and pixel format of a source image.
///
/// Rows run from top to bottom and pixels from left to right. A packed row
/// occupies `width * format.bytes_per_pixel()` bytes. Set [`stride`](Self::stride)
/// to that size plus any padding between rows. [`FrameView::new`] and
/// [`Framebuffer::new`] validate the layout against the supplied storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameLayout {
    /// Active pixels per row.
    pub width: usize,
    /// Number of rows.
    pub height: usize,
    /// Byte distance between the starts of consecutive rows.
    pub stride: usize,
    /// Channel layout of the active bytes.
    pub format: PixelFormat,
}

/// Invalid frame geometry, storage or palette.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    /// Width or height is zero.
    EmptyFrame,
    /// The required byte count exceeds `usize`.
    SizeOverflow,
    /// The stride cannot hold a complete row.
    StrideTooSmall,
    /// Storage ends before the final active pixel.
    StorageTooShort,
    /// Indexed pixels require a palette.
    MissingPalette,
    /// A palette was supplied for a direct colour or grayscale format.
    UnexpectedPalette,
    /// An indexed palette must contain 1 to 256 entries.
    InvalidPaletteLength,
    /// An active pixel references a missing palette entry.
    InvalidIndex {
        /// Zero-based source column.
        x: usize,
        /// Zero-based source row.
        y: usize,
        /// Palette index stored at this pixel.
        index: u8,
    },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyFrame => "frame width and height must be nonzero",
            Self::SizeOverflow => "frame size overflows usize",
            Self::StrideTooSmall => "stride is smaller than the active row",
            Self::StorageTooShort => "storage ends before the last pixel",
            Self::MissingPalette => "indexed frames require a palette",
            Self::UnexpectedPalette => "only indexed frames accept a palette",
            Self::InvalidPaletteLength => "palette must contain 1 to 256 entries",
            Self::InvalidIndex { x, y, index } => {
                return write!(f, "palette index {index} at ({x}, {y}) is out of range");
            }
        })
    }
}

impl std::error::Error for FrameError {}

/// A borrowed image, including its palette for indexed pixels.
///
/// Creating a view requires no allocation. [`rows`](Self::rows) gives you
/// the original bytes without row padding. [`pixel`](Self::pixel) decodes
/// one pixel at zero-based coordinates. Use [`Framebuffer`] to own the data.
///
/// # Example
///
/// An RGB buffer with four-byte row alignment has one padding byte between
/// these two pixels. The final row needs no padding.
///
/// ```
/// use graphitty::{FrameLayout, FrameView, PixelFormat};
///
/// let layout = FrameLayout { width: 1, height: 2, stride: 4, format: PixelFormat::Rgb888 };
/// let pixels = [255, 0, 0, 0, 0, 255, 0];
/// let frame = FrameView::new(layout, &pixels, None)?;
///
/// assert!(frame.rows().eq([&[255, 0, 0][..], &[0, 255, 0][..]]));
/// assert_eq!(frame.pixel(0, 1), Some([0, 255, 0, 255]));
/// assert_eq!(frame.pixel(1, 0), None);
/// # Ok::<(), graphitty::FrameError>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct FrameView<'a> {
    layout: FrameLayout,
    pixels: &'a [u8],
    palette: Option<&'a [[u8; 4]]>,
}

impl<'a> FrameView<'a> {
    /// Borrow a pixel buffer and check that every active pixel is readable.
    ///
    /// Pass a palette of 1–256 RGBA entries for [`PixelFormat::Indexed8`] and
    /// `None` for all other formats. Padding and bytes after the last active
    /// pixel are ignored, even when checking palette indices.
    ///
    /// # Errors
    /// Returns [`FrameError`] for empty or overflowing dimensions, invalid
    /// stride, truncated storage, or a palette inconsistent with the pixels.
    pub fn new(
        layout: FrameLayout,
        pixels: &'a [u8],
        palette: Option<&'a [[u8; 4]]>,
    ) -> Result<Self, FrameError> {
        let FrameLayout {
            width,
            height,
            stride,
            format,
        } = layout;
        if width == 0 || height == 0 {
            return Err(FrameError::EmptyFrame);
        }
        let row_bytes = width
            .checked_mul(format.bytes_per_pixel())
            .ok_or(FrameError::SizeOverflow)?;
        if stride < row_bytes {
            return Err(FrameError::StrideTooSmall);
        }
        let required = height
            .strict_sub(1)
            .checked_mul(stride)
            .and_then(|offset| offset.checked_add(row_bytes))
            .ok_or(FrameError::SizeOverflow)?;
        let frame = Self {
            layout,
            pixels: pixels.get(..required).ok_or(FrameError::StorageTooShort)?,
            palette,
        };
        match (format, palette) {
            (PixelFormat::Indexed8, None) => return Err(FrameError::MissingPalette),
            (PixelFormat::Indexed8, Some(entries)) => {
                if !(1..=256).contains(&entries.len()) {
                    return Err(FrameError::InvalidPaletteLength);
                }
                if entries.len() < 256 {
                    for (y, row) in frame.rows().enumerate() {
                        if let Some((x, index)) = row
                            .iter()
                            .copied()
                            .enumerate()
                            .find(|&(_, index)| usize::from(index) >= entries.len())
                        {
                            return Err(FrameError::InvalidIndex { x, y, index });
                        }
                    }
                }
            }
            (_, Some(_)) => return Err(FrameError::UnexpectedPalette),
            (_, None) => {}
        }

        Ok(frame)
    }

    /// Source geometry and format validated at construction.
    #[must_use]
    pub const fn layout(self) -> FrameLayout {
        self.layout
    }

    /// Straight RGBA entries for indexed frames, otherwise `None`.
    #[must_use]
    pub const fn palette(self) -> Option<&'a [[u8; 4]]> {
        self.palette
    }

    /// Active bytes of each row in source format, excluding padding.
    pub fn rows(self) -> impl ExactSizeIterator<Item = &'a [u8]> {
        let len = self
            .layout
            .width
            .strict_mul(self.layout.format.bytes_per_pixel());
        self.pixels
            .chunks(self.layout.stride)
            .take(self.layout.height)
            .map(move |row| row.split_at(len).0)
    }

    /// Returns straight RGBA, or `None` outside the frame.
    #[must_use]
    pub fn pixel(self, x: usize, y: usize) -> Option<[u8; 4]> {
        let FrameLayout {
            width,
            height,
            stride,
            format,
        } = self.layout;

        if x >= width || y >= height {
            return None;
        }

        let offset = y
            .strict_mul(stride)
            .strict_add(x.strict_mul(format.bytes_per_pixel()));
        let bytes = self.pixels.get(offset..)?;
        Some(match format {
            PixelFormat::Rgb888 => {
                let [red, green, blue] = *bytes.first_chunk()?;
                [red, green, blue, 255]
            }
            PixelFormat::Rgba8888 => *bytes.first_chunk()?,
            PixelFormat::Bgra8888 => {
                let [blue, green, red, alpha] = *bytes.first_chunk()?;
                [red, green, blue, alpha]
            }
            PixelFormat::Rgb565 => {
                let word = u16::from_le_bytes(*bytes.first_chunk()?);
                let red = (word >> 11) as u8;
                let green = ((word >> 5) & 63) as u8;
                let blue = (word & 31) as u8;
                [
                    (red << 3) | (red >> 2),
                    (green << 2) | (green >> 4),
                    (blue << 3) | (blue >> 2),
                    255,
                ]
            }
            PixelFormat::Indexed8 => *self.palette?.get(usize::from(*bytes.first()?))?,
            PixelFormat::Gray8 => {
                let gray = *bytes.first()?;
                [gray, gray, gray, 255]
            }
        })
    }

    /// Blend one pixel over an opaque RGB background.
    ///
    /// The blend uses the encoded channel values directly and rounds each
    /// result to the nearest byte. Returns `None` outside the frame. See
    /// [`Framebuffer`] for an indexed example.
    #[must_use]
    pub fn pixel_over(self, x: usize, y: usize, background: [u8; 3]) -> Option<[u8; 3]> {
        let [red, green, blue, opacity] = self.pixel(x, y)?;
        let alpha = u16::from(opacity);
        let inverse = 255_u16.strict_sub(alpha);
        let mut rgb = [red, green, blue];
        for (channel, bg) in rgb.iter_mut().zip(background) {
            // The weights sum to 255, so worst case, 255² + 127 fits in u16.
            let foreground = u16::from(*channel).strict_mul(alpha);
            let background = u16::from(bg).strict_mul(inverse);
            let rounded = foreground.strict_add(background).strict_add(127) / 255;
            *channel = u8::try_from(rounded).ok()?;
        }

        Some(rgb)
    }
}

/// An image that owns its pixel buffer and optional palette.
///
/// Use [`view`](Self::view) to borrow the same image for several surfaces
/// without copying the buffers or rechecking palette indices.
///
/// # Example
///
/// Blend translucent red and fully transparent black over a blue background.
///
/// ```
/// use graphitty::{FrameLayout, Framebuffer, PixelFormat};
///
/// let layout = FrameLayout { width: 2, height: 1, stride: 2, format: PixelFormat::Indexed8 };
/// let palette = vec![[0, 0, 0, 0], [255, 0, 0, 128]];
/// let image = Framebuffer::new(layout, vec![1, 0], Some(palette))?;
/// let frame = image.view();
///
/// assert_eq!(frame.pixel(0, 0), Some([255, 0, 0, 128]));
/// assert_eq!(frame.pixel_over(0, 0, [0, 0, 255]), Some([128, 0, 127]));
/// assert_eq!(frame.pixel_over(1, 0, [0, 0, 255]), Some([0, 0, 255]));
/// # Ok::<(), graphitty::FrameError>(())
/// ```
#[derive(Debug)]
pub struct Framebuffer {
    layout: FrameLayout,
    pixels: Vec<u8>,
    palette: Option<Vec<[u8; 4]>>,
}

impl Framebuffer {
    /// Takes ownership without copying. Uses the same rules as [`FrameView::new`].
    ///
    /// # Errors
    /// Returns [`FrameError`] for empty or overflowing dimensions, invalid
    /// stride, truncated storage, or a palette inconsistent with the pixels.
    pub fn new(
        layout: FrameLayout,
        pixels: Vec<u8>,
        palette: Option<Vec<[u8; 4]>>,
    ) -> Result<Self, FrameError> {
        FrameView::new(layout, &pixels, palette.as_deref())?;
        Ok(Self {
            layout,
            pixels,
            palette,
        })
    }

    /// Borrows the validated data without rescanning palette indices.
    #[must_use]
    pub fn view(&self) -> FrameView<'_> {
        FrameView {
            layout: self.layout,
            pixels: &self.pixels,
            palette: self.palette.as_deref(),
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.pixels
            .capacity()
            .strict_add(self.palette.as_ref().map_or(0, |palette| {
                palette.capacity().strict_mul(size_of::<[u8; 4]>())
            }))
    }

    /// Retain only active bytes. The validated source stride bounds the packed
    /// stride, so the packed size cannot exceed the original storage length.
    pub(crate) fn snapshot(source: FrameView<'_>) -> Self {
        let mut layout = source.layout();
        layout.stride = layout.width.strict_mul(layout.format.bytes_per_pixel());
        let mut pixels = Vec::with_capacity(layout.height.strict_mul(layout.stride));
        for row in source.rows() {
            pixels.extend_from_slice(row);
        }
        Self {
            layout,
            pixels,
            palette: source.palette().map(<[_]>::to_vec),
        }
    }

    /// Copy an already validated source rectangle into a matching snapshot.
    pub(crate) fn patch(&mut self, source: FrameView<'_>, rect: crate::PixelRect) {
        let bpp = self.layout.format.bytes_per_pixel();
        let start = rect.x.strict_mul(bpp);
        let len = rect.width.strict_mul(bpp);
        for (dest, src) in self
            .pixels
            .chunks_mut(self.layout.stride)
            .zip(source.rows())
            .skip(rect.y)
            .take(rect.height)
        {
            let dest = dest.split_at_mut(start).1.split_at_mut(len).0;
            dest.copy_from_slice(src.split_at(start).1.split_at(len).0);
        }
    }
}
