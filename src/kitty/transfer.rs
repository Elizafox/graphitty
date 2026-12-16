//! Direct uploads and edits share sampling, framing and exact byte accounting.

#[cfg(feature = "kitty-compression")]
mod compression;
#[cfg(feature = "kitty-compression")]
pub use compression::Compression;

use super::{END, reserve};
use crate::{EncodeError, FrameView, LimitError, PixelFormat, PixelRect, damage, sampling::Axis};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{Cursor, Write};

// 4096 Base64 characters. Both RGB and RGBA end on pixel boundaries.
const RAW_CHUNK: usize = 3072;

pub(super) struct Raster<'a> {
    frame: FrameView<'a>,
    x: Axis,
    y: Axis,
    id: u32,
    channels: usize,
    #[cfg(feature = "kitty-compression")]
    compression: Compression,
}

impl<'a> Raster<'a> {
    pub(super) const fn new(
        frame: FrameView<'a>,
        (width, height): (usize, usize),
        id: u32,
        #[cfg(feature = "kitty-compression")] compression: Compression,
    ) -> Self {
        let layout = frame.layout();
        let channels = match layout.format {
            PixelFormat::Rgb888 | PixelFormat::Rgb565 | PixelFormat::Gray8 => 3,
            PixelFormat::Rgba8888 | PixelFormat::Bgra8888 | PixelFormat::Indexed8 => 4,
        };
        Self {
            frame,
            id,
            channels,
            #[cfg(feature = "kitty-compression")]
            compression,
            x: Axis {
                source: layout.width,
                samples: width,
            },
            y: Axis {
                source: layout.height,
                samples: height,
            },
        }
    }

    const fn project(&self, rect: PixelRect) -> PixelRect {
        let x = self.x.boundary(rect.x);
        let y = self.y.boundary(rect.y);
        PixelRect {
            x,
            y,
            width: self.x.boundary(rect.right()).strict_sub(x),
            height: self.y.boundary(rect.bottom()).strict_sub(y),
        }
    }

    pub(super) fn upload(
        &self,
        suffix: usize,
        max: usize,
        available: usize,
    ) -> Result<(Vec<u8>, u64), EncodeError> {
        let block = self.block(None, None)?;
        #[cfg(feature = "kitty-compression")]
        if self.compression.level(block.raw).is_some() {
            return self.compressed([None], suffix, max, available);
        }
        let size = block
            .size
            .checked_add(suffix)
            .ok_or(EncodeError::Limit(LimitError::OutputBytes))?;
        let mut output = reserve(size, max, available)?;
        self.append(&block, &mut output)?;

        debug_assert_eq!(
            output.len().strict_add(suffix),
            size,
            "Kitty upload size mismatch"
        );

        Ok((output.into_bytes(), block.chunks))
    }

    /// Measure without buffering a second transfer or allocating per rectangle.
    /// A full upload also needs the cursor and placement commands.
    pub(super) fn edits(
        &self,
        regions: &mut Vec<PixelRect>,
        suffix: usize,
        max: usize,
        available: usize,
    ) -> Result<Option<(Vec<u8>, u64)>, EncodeError> {
        regions.retain(|&r| {
            let area = self.project(r);
            area.width != 0 && area.height != 0
        });
        damage::coalesce(regions, |r| self.project(r));
        let full = self.block(None, None)?;
        let full_size = full.size.saturating_add(suffix);
        let mut size = 0_usize;
        let mut commands = 0_u64;
        #[cfg(feature = "kitty-compression")]
        let mut largest = 0;
        for &rect in regions.iter() {
            let block = self.block(Some(rect), None)?;
            #[cfg(feature = "kitty-compression")]
            {
                largest = largest.max(block.raw);
            }
            size = size.saturating_add(block.size);
            commands = commands.saturating_add(block.chunks);
            if size > full_size || (size == full_size && commands >= full.chunks.saturating_add(2))
            {
                return Ok(None);
            }
        }

        #[cfg(feature = "kitty-compression")]
        if self.compression.level(full.raw).is_some() {
            // Several small edits may exceed the wire limit even when
            // a single compressed upload fits.
            if self.compression.level(largest).is_some() {
                return match self.compressed(regions.iter().copied().map(Some), 0, max, available) {
                    Err(EncodeError::Limit(LimitError::OutputBytes)) => Ok(None),
                    other => other.map(Some),
                };
            }
            if size > max {
                return Ok(None);
            }
        }

        let mut output = reserve(size, max, available)?;
        for &rect in regions.iter() {
            self.append(&self.block(Some(rect), None)?, &mut output)?;
        }

        debug_assert_eq!(output.len(), size, "Kitty edit size mismatch");
        Ok(Some((output.into_bytes(), commands)))
    }

    fn block(
        &self,
        edit: Option<PixelRect>,
        compressed: Option<usize>,
    ) -> Result<Block, EncodeError> {
        let area = edit.map_or(
            PixelRect {
                x: 0,
                y: 0,
                width: self.x.samples,
                height: self.y.samples,
            },
            |r| self.project(r),
        );
        let PixelRect {
            x,
            y,
            width,
            height,
        } = area;
        let id = self.id;
        let format = self.channels.strict_mul(8);
        let limit = EncodeError::Limit(LimitError::OutputBytes);
        let raw = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(self.channels))
            .ok_or(limit)?;
        let payload = compressed.unwrap_or(raw);
        let chunks = payload.div_ceil(RAW_CHUNK);
        let more = u8::from(chunks > 1);
        let mut header = Cursor::new([0_u8; 128]);
        // Edit the existing root frame. Default blending would leave old
        // pixels behind when a new pixel is translucent or transparent.
        let continuation = if edit.is_some() {
            write!(
                header,
                "\x1b_Ga=f,i={id},r=1,X=1,x={x},y={y},f={format},s={width},v={height},"
            )
            .map_err(|_| limit)?;
            "\x1b_Ga=f,q=2,m="
        } else {
            write!(header, "\x1b_Ga=t,f={format},s={width},v={height},i={id},")
                .map_err(|_| limit)?;
            "\x1b_Gq=2,m="
        };

        if compressed.is_some() {
            header.write_all(b"o=z,").map_err(|_| limit)?;
        }
        write!(header, "q=2,m={more};").map_err(|_| limit)?;

        let header_len = usize::try_from(header.position()).map_err(|_| limit)?;
        let size = chunks
            .strict_sub(1)
            .checked_mul(continuation.len().strict_add(2).strict_add(END.len()))
            .and_then(|n| n.checked_add(header_len.strict_add(END.len())))
            .and_then(|n| n.checked_add(base64::encoded_len(payload, true)?))
            .ok_or(limit)?;

        Ok(Block {
            area,
            raw,
            size,
            chunks: chunks as u64,
            header: header.into_inner(),
            header_len,
            continuation,
        })
    }

    fn append(&self, block: &Block, output: &mut String) -> Result<(), EncodeError> {
        self.sample(block, |chunk, offset| {
            block.append_chunk(output, chunk, offset, block.raw)
        })
    }

    fn sample(
        &self,
        block: &Block,
        mut consume: impl FnMut(&[u8], usize) -> Result<(), EncodeError>,
    ) -> Result<(), EncodeError> {
        let area = block.area;
        let mut pixels =
            (area.y..area.bottom()).flat_map(|y| (area.x..area.right()).map(move |x| (x, y)));
        let mut buffer = [0; RAW_CHUNK];
        for offset in (0..block.raw).step_by(RAW_CHUNK) {
            let remaining = block.raw.strict_sub(offset);
            let chunk = buffer.split_at_mut(remaining.min(RAW_CHUNK)).0;
            for (dst, (x, y)) in chunk.chunks_exact_mut(self.channels).zip(&mut pixels) {
                let rgba = self
                    .frame
                    .pixel(self.x.pixel(x), self.y.pixel(y))
                    .ok_or(EncodeError::UnsupportedPlacement)?;
                dst.copy_from_slice(rgba.split_at(self.channels).0);
            }

            consume(chunk, offset)?;
        }

        Ok(())
    }
}

struct Block {
    area: PixelRect,
    raw: usize,
    size: usize,
    chunks: u64,
    header: [u8; 128],
    header_len: usize,
    continuation: &'static str,
}

impl Block {
    fn append_chunk(
        &self,
        output: &mut String,
        chunk: &[u8],
        offset: usize,
        len: usize,
    ) -> Result<(), EncodeError> {
        if offset == 0 {
            let prefix = std::str::from_utf8(self.header.split_at(self.header_len).0)
                .map_err(|_| EncodeError::UnsupportedPlacement)?;
            output.push_str(prefix);
        } else {
            output.push_str(self.continuation);
            output.push_str(if len.strict_sub(offset) > RAW_CHUNK {
                "1;"
            } else {
                "0;"
            });
        }
        STANDARD.encode_string(chunk, output);
        output.push_str(END);
        Ok(())
    }
}
