//! Moving a visible image uses the same queue as drawing a new frame.

use crate::{
    Backend, CellMetrics, CellRect, Framebuffer, Placement, Presentation, Surface, SurfaceError,
    SurfaceId, SurfaceStream, invalidation::Invalidation, limits::check_snapshot,
    presentation::FrameUpdate,
};

impl SurfaceStream {
    /// Change a surface's placement or background without changing its [`SurfaceId`].
    ///
    /// If the surface has no image, the change takes effect immediately.
    /// Otherwise this method updates the waiting frame or queues a redraw of
    /// the latest image. Finish any active transfer, then call
    /// [`Self::next_presentation`] to encode the change. A newly queued redraw
    /// counts as one submission.
    ///
    /// Both reservations stay in use until the transfer finishes. A second
    /// request can replace a waiting destination. If you discard the update,
    /// present another frame or repeat the request to retry the move.
    ///
    /// Changing [`Surface::background`] repaints the whole image on text
    /// and SIXEL surfaces, even when the source pixels are unchanged.
    /// Kitty can reuse the uploaded pixels when only the placement changes.
    /// The [Kitty example](crate::guides::kitty#getting-started) shows how
    /// to move an image and send the queued redraw.
    /// See [`Presentation::vacated_cells`] for restoring exposed text.
    ///
    /// # Errors
    /// Returns [`SurfaceError`] without changing the queue if the handle,
    /// reservation or placement is invalid or the snapshot would exceed limits.
    pub fn reconfigure_surface(
        &mut self,
        id: SurfaceId,
        target: Surface,
    ) -> Result<(), SurfaceError> {
        let state = self.state(id)?;

        self.validate_surface(target, Some(id))?;

        let active = self
            .output
            .as_ref()
            .filter(|out| out.transfer.surface == id);
        let projected = active.map_or(state.surface, |out| out.destination);
        if state.target == target && (state.waiting.is_some() || projected == target) {
            return Ok(());
        }

        let image = state
            .waiting
            .as_ref()
            .map(|update| &update.frame)
            .or_else(|| active.map(|out| &out.frame))
            .or(state.committed.as_ref());
        let Some(frame) = image.map(Framebuffer::view) else {
            let (state, _, _) = self.presentation_slots(id)?;
            state.surface = target;
            state.target = target;
            return Ok(());
        };
        let placement = self.resolve(target, frame.layout())?;
        if let Some(backend) = self.backend() {
            match backend.backend() {
                Backend::Sixel => crate::sixel::geometry(placement, backend).map(|_| ()),
                Backend::Kitty => Ok(()),
                _ => crate::text::Raster::new(frame, placement, backend, target.background)
                    .map(|_| ()),
            }
            .map_err(|_| SurfaceError::UnsupportedPlacement)?;
        }
        let redraw = if state.waiting.is_none() {
            check_snapshot(frame, 0, self.available_bytes()).map_err(SurfaceError::Limit)?;
            let reuse_from = if state.kitty_id.is_some() && state.invalid == Invalidation::Clean {
                Some(self.resolve(projected, frame.layout())?)
            } else {
                None
            };
            Some(FrameUpdate {
                reuse_from,
                frame: Framebuffer::snapshot(frame),
                automatic: false,
                placement,
                rectangles: None,
            })
        } else {
            None
        };

        let (state, _, stats) = self.presentation_slots(id)?;
        state.target = target;

        // Keep the redraw mandatory if an automatic replacement matches
        // the projected source, or if the encoder abandons the presentation.
        state.invalid = Invalidation::Full;

        if let Some(update) = &mut state.waiting {
            update.placement = placement;
            update.rectangles = None;
            update.automatic = false;
        } else {
            state.waiting = redraw;
            stats.submitted = stats.submitted.saturating_add(1);
            self.ready.push_back(id);
        }

        Ok(())
    }

    pub(crate) fn previous_footprint(
        &self,
        id: SurfaceId,
    ) -> Result<Option<(Placement, CellRect)>, SurfaceError> {
        let state = self.state(id)?;
        state
            .committed
            .as_ref()
            .map(|image| {
                let placement = self.resolve(state.surface, image.view().layout())?;
                Ok((placement, placement.footprint(self.metrics)?))
            })
            .transpose()
    }
}

impl Placement {
    pub(crate) fn footprint(self, metrics: Option<CellMetrics>) -> Result<CellRect, SurfaceError> {
        match self {
            Self::Cells(cells) => Ok(cells),
            Self::Pixels {
                x,
                y,
                width,
                height,
            } => {
                let cell = metrics.ok_or(SurfaceError::MissingMetrics)?;
                let column = x.strict_div(cell.width);
                let row = y.strict_div(cell.height);
                Ok(CellRect {
                    column,
                    row,
                    columns: x.strict_add(width).div_ceil(cell.width).strict_sub(column),
                    rows: y.strict_add(height).div_ceil(cell.height).strict_sub(row),
                })
            }
        }
    }
}

impl Presentation<'_> {
    /// Cells the previous image covered that the new image leaves free.
    ///
    /// This yields at most four disjoint rectangles, excluding unused margins.
    /// A smaller source image can expose cells even if the reservation stays
    /// the same.
    ///
    /// Save the rectangles before [`encoding`](Self::encode). After the
    /// transfer finishes, redraw any text that belongs in those cells.
    /// With cleanup enabled, text backends erase the vacated cells. SIXEL
    /// blanks the entire old image before drawing the replacement, since a
    /// resize can expose pixels inside a cell that both images occupy.
    pub fn vacated_cells(&self) -> impl Iterator<Item = CellRect> + use<> {
        let new = self.cells;
        self.previous_footprint
            .into_iter()
            .flat_map(move |(_, old)| old.difference(new))
    }
}

impl CellRect {
    fn difference(self, new: Self) -> impl Iterator<Item = Self> {
        let left = self.column;
        let top = self.row;
        let right = left.strict_add(self.columns);
        let bottom = top.strict_add(self.rows);
        // Split around the intersection. A disjoint move vacates one
        // whole rectangle, regardless of which axes overlap.
        let (x0, y0, x1, y1) = if self.overlaps(new) {
            (
                new.column.max(left),
                new.row.max(top),
                new.column.strict_add(new.columns).min(right),
                new.row.strict_add(new.rows).min(bottom),
            )
        } else {
            (left, bottom, left, bottom)
        };
        [
            (left, top, right, y0),
            (left, y0, x0, y1),
            (x1, y0, right, y1),
            (left, y1, right, bottom),
        ]
        .into_iter()
        .filter(|&(column, row, end, base)| column < end && row < base)
        .map(|(column, row, end, base)| Self {
            column,
            row,
            columns: end.strict_sub(column),
            rows: base.strict_sub(row),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::CellRect;

    #[test]
    fn vacated_rectangles_cover_each_exposed_cell_exactly_once() {
        let old = CellRect {
            column: 1,
            row: 1,
            columns: 3,
            rows: 3,
        };
        let spans = (0..=4).flat_map(|start| (1..=5).map(move |len| (start, len)));
        for (column, columns) in spans.clone() {
            for (row, rows) in spans.clone() {
                let new = CellRect {
                    column,
                    row,
                    columns,
                    rows,
                };
                let pieces: Vec<_> = old.difference(new).collect();
                for y in 0..=4 {
                    for x in 0..=4 {
                        let cell = CellRect {
                            column: x,
                            row: y,
                            columns: 1,
                            rows: 1,
                        };
                        let draws = pieces.iter().filter(|part| part.overlaps(cell)).count();
                        assert_eq!(
                            draws,
                            usize::from(old.overlaps(cell) && !new.overlaps(cell)),
                            "{old:?} -> {new:?} at {cell:?}"
                        );
                    }
                }
            }
        }
    }
}
