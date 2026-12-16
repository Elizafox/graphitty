use super::{CellRect, SurfaceError, SurfaceId, SurfaceStream};
use crate::{Backend, EncodeError, kitty, output::Transfer, sixel, text};

impl SurfaceStream {
    /// Cells covered by the image that [`Self::remove_surface`] would clear.
    ///
    /// This excludes unused margins. Once the writer accepts the first byte
    /// of a move or resize, the destination counts as the visible image.
    /// Waiting frames and transfers that haven't started don't count.
    /// Returns `None` for an undrawn surface.
    ///
    /// # Errors
    /// Returns [`SurfaceError`] for a foreign or removed handle or invalid placement.
    pub fn removal_cells(&self, id: SurfaceId) -> Result<Option<CellRect>, SurfaceError> {
        if let Some(out) = self
            .output
            .as_ref()
            .filter(|out| out.transfer.surface == id && out.transfer.started())
        {
            self.state(id)?;
            let placement = self.resolve(out.destination, out.frame.view().layout())?;
            return placement.footprint(self.metrics).map(Some);
        }
        Ok(self.previous_footprint(id)?.map(|(_, cells)| cells))
    }

    /// Remove a surface and queue cleanup of its last visible image.
    ///
    /// First call [`Self::advance`] for any bytes you wrote manually.
    /// Removal discards this surface's waiting frame and cancels its encoded
    /// frame if the writer has accepted none of it. A started transfer always
    /// finishes before cleanup. Other surfaces keep their places in the queue.
    ///
    /// On success the handle is invalid. An undrawn surface releases its
    /// reservation immediately. Otherwise call [`Self::write_to`] or drain
    /// [`Self::pending_bytes`] with [`Self::advance`]. The cells, Kitty ID,
    /// and slot under [`Limits::max_surfaces`](crate::Limits::max_surfaces)
    /// stay reserved until the writer accepts the last cleanup byte.
    /// If a move has started, the cells it vacates become available as
    /// soon as the move finishes, even if cleanup is still pending.
    ///
    /// Kitty requests removal of the placement and release of its image.
    /// The terminal may retain the pixels after the placement disappears.
    /// Text and SIXEL blank the [occupied cells](Self::removal_cells) with
    /// the default background.
    /// Save those cells before removal and redraw the underlying text after
    /// cleanup. For a move already in progress, also restore the old cells
    /// reported by [`Presentation::vacated_cells`](crate::Presentation::vacated_cells).
    ///
    /// ```
    /// use graphitty::{
    ///     CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale,
    ///     Surface, SurfaceError, SurfaceStream,
    /// };
    ///
    /// let mut stream = SurfaceStream::half_blocks()?;
    /// let cells = CellRect { column: 0, row: 0, columns: 8, rows: 4 };
    /// let surface = Surface::new(cells, Scale::Stretch);
    /// let old = stream.add_surface(surface)?;
    /// let layout = FrameLayout { width: 1, height: 1, stride: 1, format: PixelFormat::Gray8 };
    /// let frame = FrameView::new(layout, &[255], None)?;
    /// let mut output = Vec::new();
    /// if let Some(update) = stream.present(old, frame, Damage::Auto)? {
    ///     update.encode()?;
    ///     stream.write_to(&mut output)?;
    /// }
    ///
    /// let restore = stream.removal_cells(old)?;
    /// stream.remove_surface(old)?;
    /// stream.write_to(&mut output)?;
    /// assert_eq!(restore, Some(cells));
    ///
    /// let new = stream.add_surface(surface)?;
    /// assert_eq!(stream.surface(old), Err(SurfaceError::UnknownSurface));
    /// assert_eq!(stream.surface(new)?, &surface);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Errors leave the stream unchanged. A foreign or removed handle returns
    /// [`SurfaceError::UnknownSurface`]. If a visible image needs cleanup and
    /// the backend cannot provide it, [`SurfaceError::CleanupRequired`] leaves
    /// the reservation in place. Reuse it with [`Self::reconfigure_surface`]
    /// and erase old graphics yourself, or finish the stream with
    /// [`ShutdownMode::Detach`](crate::ShutdownMode::Detach) before manual cleanup.
    /// For [`SurfaceError::Limit`], increase the budget or drain pending
    /// output and retry.
    pub fn remove_surface(&mut self, id: SurfaceId) -> Result<(), SurfaceError> {
        // Prepare the entire erase command before discarding any frame.
        // Advancing past the end of a started transfer must never allocate.
        let cleanup = self
            .removal_cells(id)?
            .map(|cells| self.encode_cleanup(id, cells))
            .transpose()?;

        let (state, output, _) = self.presentation_slots(id)?;
        let waiting = state.waiting.take().is_some();

        // Discard the waiting destination. A started move releases the
        // old cells on commit, leaving only its destination for cleanup.
        state.target = state.surface;
        if let Some(out) = output.as_ref().filter(|out| out.transfer.surface == id) {
            if out.transfer.started() {
                state.target = out.destination;
            } else {
                *output = None;
            }
        }

        if let Some((bytes, commands)) = cleanup {
            state.removing = true;
            self.stats.encoded(bytes.len(), commands);
            self.cleanups.push_back(Transfer::new(id, bytes));
            self.stats.peak_queued_bytes = self.stats.peak_queued_bytes.max(self.queued_bytes());
        } else {
            self.release_surface(id)?;
        }

        if waiting {
            self.ready.retain(|&queued| queued != id);
        }

        Ok(())
    }

    fn encode_cleanup(
        &self,
        id: SurfaceId,
        cells: CellRect,
    ) -> Result<(Vec<u8>, u64), SurfaceError> {
        let backend = self
            .backend()
            .filter(|backend| backend.features().cleanup)
            .ok_or(SurfaceError::CleanupRequired)?;
        let max_output = self.limits.max_output_bytes;
        let available = self.available_bytes();
        match backend.backend() {
            Backend::Kitty => {
                let number = self.kitty_id(id)?.ok_or(SurfaceError::CleanupRequired)?;
                kitty::clear(number, max_output, available)
            }
            Backend::Sixel => sixel::clear(cells, max_output, available),
            _ => text::clear(cells, max_output, available),
        }
        .map_err(|error| match error {
            EncodeError::Limit(limit) => SurfaceError::Limit(limit),
            EncodeError::UnsupportedPlacement => SurfaceError::UnsupportedPlacement,
            EncodeError::NoBackend => SurfaceError::CleanupRequired,
            #[cfg(feature = "kitty-compression")]
            EncodeError::Compression => SurfaceError::CleanupRequired,
        })
    }

    pub(crate) fn release_surface(&mut self, id: SurfaceId) -> Result<(), SurfaceError> {
        let slot = self
            .surfaces
            .get_mut(id.index)
            .filter(|slot| slot.as_ref().is_some_and(|state| state.id == id))
            .ok_or(SurfaceError::UnknownSurface)?;
        *slot = None;
        Ok(())
    }
}
