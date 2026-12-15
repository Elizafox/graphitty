use super::{SurfaceError, SurfaceId, SurfaceStream};
use crate::output::PendingOutput;

impl SurfaceStream {
    /// Release an undrawn surface, its cells, and any reserved Kitty ID.
    ///
    /// This discards the surface's waiting frame and cancels its first
    /// transfer if the writer has accepted none of its bytes. Call
    /// [`Self::advance`] first for any bytes you wrote manually. Other
    /// surfaces keep their handles and their places in the queue.
    ///
    /// The old handle stays invalid even if you reserve the same cells again.
    /// The removed surface no longer counts towards
    /// [`Limits::max_surfaces`](crate::Limits::max_surfaces).
    ///
    /// ```
    /// use graphitty::{CellRect, Scale, Surface, SurfaceError, SurfaceStream};
    ///
    /// let mut stream = SurfaceStream::half_blocks()?;
    /// let cells = CellRect { column: 0, row: 0, columns: 8, rows: 4 };
    /// let surface = Surface::new(cells, Scale::Stretch);
    /// let old = stream.add_surface(surface)?;
    /// stream.remove_surface(old)?;
    /// let new = stream.add_surface(surface)?;
    /// assert_eq!(stream.surface(old), Err(SurfaceError::UnknownSurface));
    /// assert_eq!(stream.surface(new)?, &surface);
    /// # Ok::<(), SurfaceError>(())
    /// ```
    ///
    /// # Errors
    /// Returns [`SurfaceError::UnknownSurface`] for a foreign or removed handle.
    /// Once a frame has been committed or a transfer has started, returns
    /// [`SurfaceError::CleanupRequired`]. Errors leave the stream unchanged.
    pub fn remove_surface(&mut self, id: SurfaceId) -> Result<(), SurfaceError> {
        let state = self.state(id)?;
        let active = self.output.as_ref().filter(|out| out.surface == id);
        if state.committed.is_some() || active.is_some_and(PendingOutput::started) {
            return Err(SurfaceError::CleanupRequired);
        }

        let waiting = state.waiting.is_some();
        let slot = self
            .surfaces
            .get_mut(id.index)
            .ok_or(SurfaceError::UnknownSurface)?;
        *slot = None;
        if waiting {
            self.ready.retain(|&queued| queued != id);
        }
        if active.is_some() {
            self.output = None;
        }
        Ok(())
    }
}
