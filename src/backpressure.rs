use crate::presentation::{FrameUpdate, compatible};
use crate::{Damage, FrameView, PresentError, Presentation, Requirement, SurfaceId, SurfaceStream};

/// How [`SurfaceStream::submit`] handles a busy stream.
///
/// The stream is busy if any surface has bytes left to write or a frame
/// waiting for encoding. No policy changes a transfer once it is encoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backpressure {
    /// Return [`PresentError::OutputPending`] without consuming the submission.
    Reject,
    /// Discard the arriving frame. If the next accepted update for this
    /// surface uses explicit damage, supply a complete image for comparison.
    DropNewest,
    /// Keep one waiting image per surface. Replacing it preserves its place in the queue.
    KeepLatest,
}

/// What action [`SurfaceStream::submit`] performed  with a frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmitOutcome {
    /// Added a surface to the encoding queue.
    Queued,
    /// Updated that surface's waiting image in place.
    Replaced,
    /// Discarded the incoming frame under [`Backpressure::DropNewest`].
    Dropped,
    /// No new work. If an automatic submission matches the image already
    /// sent or being written, it cancels any waiting frame for that surface.
    Unchanged,
}

impl SurfaceStream {
    /// Number of surfaces awaiting encoding, excluding the active transfer.
    #[must_use]
    pub fn waiting_count(&self) -> usize {
        self.ready.len()
    }

    /// Queue a frame for [`Self::next_presentation`] and return its [`SubmitOutcome`].
    ///
    /// With [`Backpressure::KeepLatest`], a full or automatic submission
    /// replaces any waiting image for the same surface. Explicit patches
    /// accumulate in that image. The stream combines their damage into one
    /// bounding rectangle.
    ///
    /// After [`SubmitOutcome::Dropped`], supply all current pixels in the next
    /// frame for that surface. Even with explicit damage, the stream compares
    /// the entire image to catch changes it missed. After a rejection, a submission
    /// should be retried by the user.
    ///
    /// # Example
    ///
    /// A receiver takes one greyscale byte per frame. Frame 3 replaces frame 2
    /// while the writer is still busy with frame 1.
    ///
    /// ```
    /// use graphitty::{Backpressure, CellRect, Confinement, Damage, FrameLayout,
    ///     FrameView, PixelFormat, Scale, SubmitOutcome, Surface, SurfaceStream};
    ///
    /// let mut stream = SurfaceStream::new(None, Confinement::Strict)?;
    /// let cells = CellRect { column: 0, row: 0, columns: 1, rows: 1 };
    /// let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
    /// let layout = FrameLayout { width: 1, height: 1, stride: 1, format: PixelFormat::Gray8 };
    /// let mut receiver = Vec::new();
    /// let first = FrameView::new(layout, &[1], None)?;
    /// if let Some(update) = stream.present(id, first, Damage::Full)? {
    ///     update.queue_output(vec![1])?;
    /// }
    ///
    /// for (value, outcome) in [(2, SubmitOutcome::Queued), (3, SubmitOutcome::Replaced)] {
    ///     let pixels = [value];
    ///     let frame = FrameView::new(layout, &pixels, None)?;
    ///     assert_eq!(stream.submit(id, frame, Damage::Auto, Backpressure::KeepLatest)?, outcome);
    /// }
    ///
    /// stream.write_to(&mut receiver)?;
    /// while let Some(update) = stream.next_presentation()? {
    ///     let bytes = update.frame().rows().flatten().copied().collect();
    ///     update.queue_output(bytes)?;
    ///     stream.write_to(&mut receiver)?;
    /// }
    ///
    /// assert_eq!(receiver, [1, 3]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Returns [`PresentError::OutputPending`] if the stream is busy and the
    /// policy is [`Backpressure::Reject`]. Otherwise, placement, frame size
    /// and damage must be valid even for dropped frames. Exceeding a stream
    /// limit returns [`PresentError::Limit`].
    pub fn submit(
        &mut self,
        surface: SurfaceId,
        frame: FrameView<'_>,
        damage: Damage<'_>,
        policy: Backpressure,
    ) -> Result<SubmitOutcome, PresentError> {
        let outcome = self.try_submit(surface, frame, damage, policy)?;
        self.stats.submitted = self.stats.submitted.saturating_add(1);
        if outcome == SubmitOutcome::Unchanged {
            self.stats.unchanged = self.stats.unchanged.saturating_add(1);
        }
        Ok(outcome)
    }

    fn try_submit(
        &mut self,
        surface: SurfaceId,
        frame: FrameView<'_>,
        damage: Damage<'_>,
        policy: Backpressure,
    ) -> Result<SubmitOutcome, PresentError> {
        let busy = !self.pending_bytes().is_empty() || !self.ready.is_empty();
        if busy && policy == Backpressure::Reject {
            return Err(PresentError::OutputPending);
        }

        let rectangles = match damage {
            Damage::Rectangles(rects) => rects.len(),
            _ => 0,
        };
        self.limits
            .check_frame(frame, rectangles)
            .map_err(PresentError::Limit)?;
        let layout = frame.layout();
        let placement = self
            .placement(surface, layout)
            .map_err(PresentError::Surface)?;
        if let Damage::Rectangles(rects) = damage
            && let Some(index) = rects
                .iter()
                .position(|rect| !rect.fits(layout.width, layout.height))
        {
            return Err(PresentError::InvalidRectangle(index));
        }

        let available = self.available_bytes();
        let max_regions = if self
            .backend()
            .is_none_or(|backend| backend.supports(Requirement::PartialUpdates))
        {
            self.limits.max_damage_rectangles
        } else {
            0
        };
        let (state, output, stats) = self
            .presentation_slots(surface)
            .map_err(PresentError::Surface)?;
        if busy && policy == Backpressure::DropNewest {
            state.skipped = true;
            return Ok(SubmitOutcome::Dropped);
        }

        if !state.skipped
            && let Damage::Rectangles(rects) = damage
            && let Some(waiting) = &mut state.waiting
        {
            return waiting
                .merge(frame, rects, placement, available)
                .map_err(PresentError::Limit);
        }

        // Only the immutable transfer is guaranteed to finish before this
        // image can be encoded.
        let previous = output
            .as_ref()
            .filter(|active| active.transfer.surface == surface)
            .map(|active| &active.frame)
            .or(state.committed.as_ref())
            .map(crate::Framebuffer::view)
            .filter(|old| {
                compatible(*old, frame)
                    && (damage == Damage::Auto || old.palette() == frame.palette())
            });
        if previous.is_some()
            && (damage == Damage::Auto
                || (state.skipped && matches!(damage, Damage::Rectangles(_))))
        {
            stats.pixels_examined = stats
                .pixels_examined
                .saturating_add(layout.width.strict_mul(layout.height) as u64);
        }

        let replacing = state.waiting.is_some();
        state.waiting = FrameUpdate::prepare(
            previous,
            frame,
            damage,
            placement,
            max_regions,
            state,
            available,
        )
        .map_err(PresentError::Limit)?;
        state.skipped = false;
        if state.waiting.is_none() {
            if replacing {
                self.ready.retain(|&id| id != surface);
            }
            Ok(SubmitOutcome::Unchanged)
        } else if replacing {
            Ok(SubmitOutcome::Replaced)
        } else {
            self.ready.push_back(surface);
            Ok(SubmitOutcome::Queued)
        }
    }

    /// Take the oldest waiting frame, or return `None` if the queue is empty.
    ///
    /// Finish writing [`Self::pending_bytes`] before calling this method.
    /// The returned presentation includes any repaint requests made while
    /// the frame waited. Dropping it discards the frame. The committed image
    /// and pending repaint requests stay intact.
    ///
    /// # Errors
    /// Returns [`PresentError::OutputPending`] while bytes remain in flight.
    pub fn next_presentation(&mut self) -> Result<Option<Presentation<'_>>, PresentError> {
        if !self.pending_bytes().is_empty() {
            return Err(PresentError::OutputPending);
        }

        let mut available = self.available_bytes();
        let max_regions = self.limits.max_damage_rectangles;
        let max_output = self.limits.max_output_bytes;
        let backend = self.backend();
        let Some(&surface) = self.ready.front() else {
            return Ok(None);
        };
        let previous_footprint = self
            .previous_footprint(surface)
            .map_err(PresentError::Surface)?;
        let metrics = self.metrics;
        self.ready.pop_front();
        let (state, output, stats) = self
            .presentation_slots(surface)
            .map_err(PresentError::Surface)?;
        let Some(mut update) = state.waiting.take() else {
            return Ok(None);
        };
        state
            .invalid
            .apply(&mut update, max_regions, &mut available);

        Ok(Some(Presentation {
            state,
            previous_footprint,
            cells: update
                .placement
                .footprint(metrics)
                .map_err(PresentError::Surface)?,
            backend,
            surface,
            output,
            stats,
            available,
            max_output,
            prepared: update,
        }))
    }
}
