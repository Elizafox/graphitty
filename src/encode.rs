use crate::{Backend, LimitError, Presentation, kitty, sixel, text};
use std::fmt;

/// Failure to encode a prepared image. No bytes are queued on failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodeError {
    /// The stream was constructed without selecting a rendering protocol.
    NoBackend,
    /// The destination cannot be represented by the selected protocol.
    UnsupportedPlacement,
    /// The zlib encoder failed while compressing Kitty pixels.
    #[cfg(feature = "kitty-compression")]
    Compression,
    /// The encoded transfer would exceed the stream's resource budget.
    Limit(LimitError),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBackend => f.write_str("encoding requires a selected backend"),
            Self::UnsupportedPlacement => f.write_str("backend cannot represent this placement"),
            #[cfg(feature = "kitty-compression")]
            Self::Compression => f.write_str("Kitty pixel compression failed"),
            Self::Limit(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for EncodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Limit(error) => Some(error),
            _ => None,
        }
    }
}

impl Presentation<'_> {
    /// Encode this update with the selected [`Backend`] and queue the bytes.
    ///
    /// Call [`write_to`](crate::SurfaceStream::write_to) to send the transfer,
    /// or use [`pending_bytes`](crate::SurfaceStream::pending_bytes) and
    /// [`advance`](crate::SurfaceStream::advance) to track short writes yourself.
    /// If sampling or colour conversion hides the change, the encoder can
    /// commit the update immediately without queuing bytes.
    ///
    /// # Partial updates
    ///
    /// The encoder may expand [`damage`](Self::damage) to cell boundaries or
    /// send a full image if that takes fewer bytes. The following bounds apply
    /// to a valid, stationary image with partial updates enabled and enough
    /// memory for one damage rectangle.
    ///
    /// | Backend | Change | Maximum transfer |
    /// | --- | --- | ---: |
    /// | [Text backends](crate::guides::text) | One pixel at one source pixel per sample, screen coordinates up to 9999 | 72 bytes |
    /// | [`Backend::Kitty`] | One pixel in the uploaded image | 85 bytes |
    /// | [`Backend::Sixel`] | One 8×16 pixel cell with unchanged colour mapping | 4 KiB |
    ///
    /// These sizes include protocol commands. A SIXEL cell can contain 128
    /// colours across three six-row bands. Each rectangle costs two commands
    /// for cursor positioning and graphics.
    ///
    /// # Errors
    ///
    /// Returns [`EncodeError`] if the stream has no backend, the backend cannot
    /// represent the placement, compression fails, or the transfer exceeds a [`limit`](crate::Limits).
    /// The stream discards this update and queues no bytes. Present the frame
    /// again after correcting the problem.
    pub fn encode(mut self) -> Result<(), EncodeError> {
        let (bytes, commands) = self.encode_bytes()?;
        self.queue_output_with_commands(bytes, commands)
            .map_err(EncodeError::Limit)
    }

    pub(crate) fn encode_bytes(&mut self) -> Result<(Vec<u8>, u64), EncodeError> {
        let selected = self.backend.ok_or(EncodeError::NoBackend)?;
        match selected.backend() {
            Backend::Kitty => kitty::encode(self, selected),
            Backend::Sixel => sixel::encode(self, selected),
            _ => text::encode(self, selected),
        }
    }
}
