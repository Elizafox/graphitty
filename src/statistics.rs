use crate::{FrameLayout, PixelRect, SurfaceStream};

/// Frame counts and byte totals for one [`SurfaceStream`].
///
/// [`SurfaceStream::statistics`] reports bytes as the writer accepts them.
/// A frame counts as transmitted when the update is complete, even if the
/// encoder needed zero bytes; the terminal may still be drawing it.
///
/// Counts saturate at `u64::MAX`. [`queued_bytes`](Self::queued_bytes) and
/// [`peak_queued_bytes`](Self::peak_queued_bytes) measure pending output.
/// For total heap use, see [`SurfaceStream::working_bytes`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    /// Successful submissions, including dropped and unchanged frames and
    /// redraws queued by [`SurfaceStream::reconfigure_surface`].
    pub submitted: u64,
    /// Complete updates accepted by the transport or confirmed by the caller.
    pub transmitted: u64,
    /// Frames discarded on arrival, replaced while waiting, abandoned
    /// before encoding, or cancelled by surface removal or shutdown.
    pub dropped: u64,
    /// Calls to [`SurfaceStream::present`] that returned `None` and submissions
    /// that returned [`Unchanged`](crate::SubmitOutcome::Unchanged).
    pub unchanged: u64,
    /// Transmitted full redraws.
    pub full_updates: u64,
    /// Transmitted updates with source rectangles.
    pub partial_updates: u64,
    /// Source pixels compared for automatic damage or recovery after a drop.
    pub pixels_examined: u64,
    /// Source pixels covered by transmitted updates, counting overlapping
    /// rectangles once per draw.
    pub pixels_updated: u64,
    /// Commands queued by the encoder, independent of the number of writes.
    pub commands: u64,
    /// Bytes accepted into the output queue.
    pub bytes_encoded: u64,
    /// Bytes accepted via [`advance`](SurfaceStream::advance) or
    /// [`write_to`](SurfaceStream::write_to). [`Presentation::commit`](crate::Presentation::commit)
    /// records a frame without adding bytes or commands.
    pub bytes_written: u64,
    /// Unwritten bytes in the current frame and all queued cleanup commands,
    /// excluding frames awaiting encoding.
    pub queued_bytes: usize,
    /// Largest unwritten encoded byte count.
    pub peak_queued_bytes: usize,
}

/// Retain only the counters needed when the final byte is acknowledged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UpdateStats {
    partial: bool,
    pixels: u64,
}

impl UpdateStats {
    pub(crate) fn new(layout: FrameLayout, rectangles: Option<&[PixelRect]>) -> Self {
        let pixels = rectangles.map_or_else(
            || layout.width.strict_mul(layout.height) as u64,
            |rects| {
                rects.iter().fold(0_u64, |sum, rect| {
                    sum.saturating_add(rect.width.strict_mul(rect.height) as u64)
                })
            },
        );
        Self {
            partial: rectangles.is_some(),
            pixels,
        }
    }
}

impl Statistics {
    pub(crate) fn encoded(&mut self, len: usize, commands: u64) {
        self.commands = self.commands.saturating_add(commands);
        self.bytes_encoded = self.bytes_encoded.saturating_add(len as u64);
        self.peak_queued_bytes = self.peak_queued_bytes.max(len);
    }

    pub(crate) const fn complete(&mut self, update: UpdateStats) {
        self.transmitted = self.transmitted.saturating_add(1);
        self.pixels_updated = self.pixels_updated.saturating_add(update.pixels);
        if update.partial {
            self.partial_updates = self.partial_updates.saturating_add(1);
        } else {
            self.full_updates = self.full_updates.saturating_add(1);
        }
    }
}

impl SurfaceStream {
    pub(crate) fn queued_bytes(&self) -> usize {
        let frame = self
            .output
            .as_ref()
            .map_or(0, |out| out.transfer.remaining().len());
        self.cleanups.iter().fold(frame, |total, cleanup| {
            total.strict_add(cleanup.remaining().len())
        })
    }

    /// Snapshot the stream's counters without resetting them.
    #[must_use]
    pub fn statistics(&self) -> Statistics {
        let mut stats = self.stats;
        stats.queued_bytes = self.queued_bytes();

        // A caller cannot observe the stream while holding a Presentation.
        // Therefore, every submission is accounted for, even on guard drop.
        stats.dropped = stats
            .submitted
            .saturating_sub(stats.transmitted)
            .saturating_sub(stats.unchanged)
            .saturating_sub(self.waiting_count() as u64)
            .saturating_sub(u64::from(self.output.is_some()));

        stats
    }
}
