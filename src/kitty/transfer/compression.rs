//! Compress one upload or edit at a time, before Base64 and chunking.
use super::{Block, RAW_CHUNK, Raster};
use crate::{EncodeError, LimitError, PixelRect};
use flate2::{Compress, FlushCompress, Status};

/// Lossless zlib compression for Kitty graphics (`kitty-compression` feature).
///
/// Set this with [`SelectedBackend::with_kitty_compression`](crate::SelectedBackend::with_kitty_compression).
/// Each upload or edit uses a separate zlib stream. All modes keep the
/// original encoding when compression would not save bytes or there is
/// insufficient working memory for the compressor.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Compression {
    /// Send uncompressed pixels. This is the default even with the feature enabled.
    #[default]
    Disabled,
    /// Try fast compression on blocks with at least 256 bytes of pixel data.
    Auto,
    /// Try fast compression even on small edits.
    Fast,
    /// Use the highest compression level, at greater CPU cost.
    Best,
}

impl Compression {
    pub(super) const fn level(self, bytes: usize) -> Option<flate2::Compression> {
        // Even a minimal zlib stream needs a header, a block, and a checksum.
        // The o=z, field also costs four bytes.
        if bytes <= 12 {
            return None;
        }
        match self {
            Self::Disabled => None,
            Self::Auto if bytes < 256 => None,
            Self::Auto | Self::Fast => Some(flate2::Compression::fast()),
            Self::Best => Some(flate2::Compression::best()),
        }
    }
}

// flate2::Compress owns its dictionary, match tables, and DEFLATE buffers.
// Allow 512 KiB for the Rust backend (miniz_oxide uses about 320 KiB).
// The compressed bytes and the transfer are charged separately.
const WORKSPACE: usize = 512 * 1024;
const MEMORY: EncodeError = EncodeError::Limit(LimitError::WorkingBytes);
const OUTPUT: EncodeError = EncodeError::Limit(LimitError::OutputBytes);

impl Raster<'_> {
    pub(super) fn compressed(
        &self,
        edits: impl IntoIterator<Item = Option<PixelRect>>,
        suffix: usize,
        max: usize,
        available: usize,
    ) -> Result<(Vec<u8>, u64), EncodeError> {
        let mut output = String::new();
        let mut commands = 0_u64;
        for edit in edits {
            let raw = self.block(edit, None)?;
            let free = available.strict_sub(output.capacity());
            let budget = free
                .saturating_sub(WORKSPACE)
                .min(max.saturating_sub(output.len()));
            let compressed = self.deflate(&raw, budget)?;
            let candidate = compressed
                .as_ref()
                .map(|data| self.block(edit, Some(data.len())))
                .transpose()?;
            // After deflate returns, the compressor is gone but the compressed
            // block must still fit alongside the growing Base64 transfer.
            let fits = |block: &Block, data: &Vec<u8>| {
                output
                    .len()
                    .saturating_add(block.size)
                    .saturating_add(suffix)
                    <= available.strict_sub(data.capacity())
            };
            let (block, data) = match (candidate, compressed) {
                (Some(block), Some(data)) if block.size < raw.size && fits(&block, &data) => {
                    (block, Some(data))
                }
                _ => (raw, None),
            };

            let additional = block.size.checked_add(suffix).ok_or(OUTPUT)?;
            let required = output.len().checked_add(additional).ok_or(OUTPUT)?;
            if required > max {
                return Err(OUTPUT);
            }
            let remaining = available.strict_sub(data.as_ref().map_or(0, Vec::capacity));
            if required > remaining {
                return Err(MEMORY);
            }
            if required > output.capacity() {
                let target = output
                    .capacity()
                    .saturating_mul(2)
                    .max(required)
                    .min(remaining)
                    .min(max);
                output
                    .try_reserve_exact(target.strict_sub(output.len()))
                    .map_err(|_| MEMORY)?;
            }
            if let Some(data) = data {
                for (i, chunk) in data.chunks(RAW_CHUNK).enumerate() {
                    block.append_chunk(&mut output, chunk, i.strict_mul(RAW_CHUNK), data.len())?;
                }
            } else {
                self.append(&block, &mut output)?;
            }
            commands = commands.saturating_add(block.chunks);
        }
        Ok((output.into_bytes(), commands))
    }

    fn deflate(&self, block: &Block, budget: usize) -> Result<Option<Vec<u8>>, EncodeError> {
        let Some(level) = self.compression.level(block.raw) else {
            return Ok(None);
        };
        let cap = budget.min(block.raw);
        if cap == 0 {
            return Ok(None);
        }
        let mut encoder = Compress::new(level, true);
        let mut data = Vec::new();
        let mut written = 0;
        let result = self.sample(block, |chunk, offset| {
            let last = offset.strict_add(chunk.len()) == block.raw;
            let flush = if last {
                FlushCompress::Finish
            } else {
                FlushCompress::None
            };
            let mut input = chunk;
            loop {
                if written == data.len() {
                    if data.len() == cap {
                        return Err(MEMORY);
                    }
                    let grow = data.len().max(1024).min(cap.strict_sub(data.len()));
                    data.try_reserve_exact(grow).map_err(|_| MEMORY)?;
                    // Initialise each byte once. Some flate2 backends zero
                    // all spare capacity on every call to compress_vec.
                    data.resize(data.len().strict_add(grow), 0);
                }
                let before = encoder.total_in();
                let previous = written;
                let status = encoder
                    .compress(input, data.split_at_mut(written).1, flush)
                    .map_err(|_| EncodeError::Compression)?;
                let consumed = usize::try_from(encoder.total_in().strict_sub(before))
                    .map_err(|_| EncodeError::Compression)?;
                written =
                    usize::try_from(encoder.total_out()).map_err(|_| EncodeError::Compression)?;
                input = input.split_at(consumed).1;
                if status == Status::StreamEnd {
                    return if last && input.is_empty() {
                        Ok(())
                    } else {
                        Err(EncodeError::Compression)
                    };
                }
                if !last && input.is_empty() {
                    return Ok(());
                }
                if consumed == 0 && written == previous {
                    return Err(EncodeError::Compression);
                }
            }
        });
        match result {
            Ok(()) => {
                data.truncate(written);
                Ok(Some(data))
            }
            // The candidate exceeded the scratch budget or reached the raw
            // length. The ordinary transfer may still fit.
            Err(MEMORY) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
