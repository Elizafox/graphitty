//! Repaint requests survive subsequent source edits and short writes.

use crate::{
    PixelRect, PresentError, SurfaceError, SurfaceId, SurfaceStream, presentation::FrameUpdate,
    surface::SurfaceState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Invalidation {
    Clean,
    Region(PixelRect),
    Full,
}

impl Invalidation {
    /// An otherwise unchanged submission still needs a snapshot. A region
    /// that cannot fit the metadata budget can always become a full repaint.
    pub(crate) fn repaint(self, max_regions: usize, room: usize) -> Option<Vec<PixelRect>> {
        match self {
            Self::Region(rect) if max_regions > 0 && room >= size_of::<PixelRect>() => {
                Some(vec![rect])
            }
            _ => None,
        }
    }

    /// Include damage received after submission, even for a waiting image.
    pub(crate) fn apply(self, update: &mut FrameUpdate, max_regions: usize, available: &mut usize) {
        if self == Self::Clean {
            return;
        }

        update.automatic = false;
        let Some(areas) = &mut update.rectangles else {
            return;
        };
        let bytes = size_of::<PixelRect>();
        let Self::Region(rect) = self else {
            *available = available.strict_add(areas.capacity().strict_mul(bytes));
            update.rectangles = None;
            return;
        };
        if areas.iter().any(|&area| area.union(rect) == area) {
            return;
        }

        // Keep distant repairs separate when space permits. If metadata
        // is exhausted, expand an existing draw without losing any damage.
        if areas.len() < max_regions {
            if areas.len() == areas.capacity()
                && *available >= bytes
                && areas.try_reserve_exact(1).is_ok()
            {
                *available = available.strict_sub(bytes);
            }
            if areas.len() < areas.capacity() {
                areas.push(rect);
                crate::damage::coalesce(areas, std::convert::identity);
                return;
            }
        }

        if let Some(first) = areas.first_mut() {
            *first = first.union(rect);
        }
    }
}

impl SurfaceState {
    const fn invalidate(&mut self, invalid: Invalidation) {
        if let Some(waiting) = &mut self.waiting {
            waiting.reuse_from = None;
        }
        self.invalid = invalid;
    }
}

impl SurfaceStream {
    /// Mark a region for repainting after something else drew over it.
    ///
    /// Give the rectangle in source pixels, before scaling. Use the image
    /// currently being written for this surface, or its last committed image
    /// if no transfer is in progress. Before the first frame, the entire
    /// image needs repainting. Repeated requests form one bounding rectangle.
    ///
    /// This call sends nothing. The next [`Self::next_presentation`] for the
    /// surface includes the repair. If no frame is waiting, present again
    /// with [`Damage::Auto`](crate::Damage::Auto) or an empty rectangle list.
    /// Use [`Self::invalidate_surface`] if a Kitty image was deleted.
    ///
    /// # Errors
    /// Returns [`PresentError::Surface`] for a foreign or removed handle or
    /// [`PresentError::InvalidRectangle`] for an empty, overflowing or
    /// out-of-bounds rectangle.
    pub fn invalidate_region(
        &mut self,
        surface: SurfaceId,
        rect: PixelRect,
    ) -> Result<(), PresentError> {
        let (state, output, _) = self
            .presentation_slots(surface)
            .map_err(PresentError::Surface)?;
        let image = output
            .as_ref()
            .filter(|active| active.transfer.surface == surface)
            .map(|active| &active.frame)
            .or(state.committed.as_ref());
        let (width, height) = image.map_or((usize::MAX, usize::MAX), |frame| {
            let layout = frame.view().layout();
            (layout.width, layout.height)
        });
        if !rect.fits(width, height) {
            return Err(PresentError::InvalidRectangle(0));
        }

        let invalid = match state.invalid {
            Invalidation::Full => Invalidation::Full,
            _ if image.is_none() => Invalidation::Full,
            Invalidation::Clean => Invalidation::Region(rect),
            Invalidation::Region(old) => Invalidation::Region(old.union(rect)),
        };
        state.invalidate(invalid);

        Ok(())
    }

    /// Redraw the whole image the next time this surface is presented.
    ///
    /// Any transfer already in progress finishes unchanged. The repaint
    /// request applies to the following frame.
    ///
    /// # Errors
    /// Returns [`SurfaceError::UnknownSurface`] for a foreign or removed handle.
    pub fn invalidate_surface(&mut self, surface: SurfaceId) -> Result<(), SurfaceError> {
        let (state, _, _) = self.presentation_slots(surface)?;
        state.invalidate(Invalidation::Full);
        Ok(())
    }

    /// Mark every surface for repainting, for example after a screen clear.
    /// Each surface repaints on its next presentation.
    pub fn invalidate_all(&mut self) {
        for state in self.surfaces.iter_mut().flatten() {
            state.invalidate(Invalidation::Full);
        }
    }
}
