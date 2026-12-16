use crate::damage::{self, Plan};
use crate::output::{PendingOutput, Transfer};
use crate::{
    Backpressure, FrameView, Framebuffer, LimitError, Placement, Statistics, SubmitOutcome,
    SurfaceError, SurfaceId, SurfaceStream, limits::check_snapshot, statistics::UpdateStats,
};
use crate::{invalidation::Invalidation, surface::SurfaceState};
use std::fmt;

/// A nonempty rectangle within the source image, before scaling or alignment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelRect {
    /// First source column, starting at zero.
    pub x: usize,
    /// First source row, starting at zero.
    pub y: usize,
    /// Number of source columns.
    pub width: usize,
    /// Number of source rows.
    pub height: usize,
}

impl PixelRect {
    pub(crate) fn fits(self, width: usize, height: usize) -> bool {
        self.width != 0
            && self.height != 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|end| end <= width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|end| end <= height)
    }
}

/// Which source pixels to take from the supplied [`FrameView`].
///
/// Damage applies to one frame on one surface. Always supply a valid view
/// of the whole image. The first frame and any change in dimensions or
/// pixel format require a complete image, even with an empty rectangle list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Damage<'a> {
    /// Redraw the complete frame even if the pixels have not changed.
    Full,
    /// Compare with the image that will precede this frame on the surface.
    ///
    /// This comparison ignores row padding and looks up indexed colours in
    /// each frame's palette. It finds changed pixels in 8×8 tiles, and merges
    /// adjacent regions. If a transfer is in progress for this surface, its
    /// image is considered the reference. A replaceable waiting frame is never
    /// considered eligible to be a reference.
    Auto,
    /// Copy the pixels inside these source rectangles, keeping the previous
    /// image elsewhere. Rectangles may overlap, and request a repaint even
    /// when their pixels match. An empty list leaves the source unchanged,
    /// and still allows a repaint after invalidation.
    ///
    /// A palette change requires a complete image. After
    /// [`Backpressure::DropNewest`] skips a frame, graphitty also compares
    /// the entire next accepted image to recover missed changes.
    ///
    /// # Example
    ///
    /// Only the right pixel changes. The zero outside the patch is ignored.
    ///
    /// ```
    /// use graphitty::{
    ///     CellRect, Confinement, Damage, FrameLayout, FrameView, PixelFormat, PixelRect,
    ///     Scale, Surface, SurfaceStream,
    /// };
    ///
    /// let mut stream = SurfaceStream::new(None, Confinement::Strict)?;
    /// let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
    /// let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
    /// let layout = FrameLayout { width: 2, height: 1, stride: 2, format: PixelFormat::Gray8 };
    ///
    /// // A custom receiver accepts one row of greyscale bytes per frame.
    /// let mut received = Vec::new();
    /// let right = PixelRect { x: 1, y: 0, width: 1, height: 1 };
    /// for (pixels, damage) in [
    ///     ([50, 100], Damage::Full),
    ///     ([0, 200], Damage::Rectangles(&[right])),
    /// ] {
    ///     let frame = FrameView::new(layout, &pixels, None)?;
    ///     if let Some(update) = stream.present(id, frame, damage)? {
    ///         let bytes = update.frame().rows().flatten().copied().collect();
    ///         update.queue_output(bytes)?;
    ///         stream.write_to(&mut received)?;
    ///     }
    /// }
    ///
    /// assert_eq!(received, [50, 100, 50, 200]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    Rectangles(&'a [PixelRect]),
}

/// Failure to prepare a presentation. The committed image remains unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentError {
    /// The given submission exceeds a configured stream limit.
    Limit(LimitError),
    /// An update is transmitting or waiting to be encoded.
    OutputPending,
    /// The surface handle or placement is invalid for this frame.
    Surface(SurfaceError),
    /// Zero-based position of the first empty or out-of-bounds rectangle.
    InvalidRectangle(usize),
}

impl fmt::Display for PresentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(error) => error.fmt(f),
            Self::OutputPending => {
                f.write_str("finish pending work before presenting another frame")
            }
            Self::Surface(error) => error.fmt(f),
            Self::InvalidRectangle(index) => write!(
                f,
                "damage rectangle {index} is empty or outside the source frame"
            ),
        }
    }
}

impl std::error::Error for PresentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Surface(error) => Some(error),
            Self::Limit(error) => Some(error),
            Self::OutputPending | Self::InvalidRectangle(_) => None,
        }
    }
}

/// A frame ready to encode for one surface.
///
/// The presentation owns a copy of the resulting image and borrows the stream
/// exclusively. Call [`encode`](Self::encode) to use the selected backend or
/// [`queue_output`](Self::queue_output) to supply your own bytes. Dropping the
/// presentation discards the update and leaves the previous frame in place.
#[must_use = "queue the encoded output or commit after the transport accepts the update"]
#[derive(Debug)]
pub struct Presentation<'stream> {
    pub(crate) backend: Option<crate::SelectedBackend>,
    pub(crate) surface: SurfaceId,
    pub(crate) output: &'stream mut Option<PendingOutput>,
    pub(crate) state: &'stream mut SurfaceState,
    pub(crate) previous_footprint: Option<(Placement, crate::CellRect)>,
    pub(crate) cells: crate::CellRect,
    pub(crate) prepared: FrameUpdate,
    pub(crate) stats: &'stream mut Statistics,
    pub(crate) available: usize,
    pub(crate) max_output: usize,
}

/// A queued image owns its pixels so the application can reuse the source
/// buffer while another surface is writing.
#[derive(Debug)]
pub(crate) struct FrameUpdate {
    /// Previous destination when only the placement changed and the terminal
    /// image is still valid. Source edits and external damage cancel reuse.
    pub(crate) reuse_from: Option<Placement>,
    pub(crate) frame: Framebuffer,
    pub(crate) automatic: bool,
    pub(crate) placement: Placement,
    pub(crate) rectangles: Option<Vec<PixelRect>>,
}

impl Presentation<'_> {
    /// Which surface this update belongs to, useful with [`SurfaceStream::next_presentation`].
    #[must_use]
    pub const fn surface(&self) -> SurfaceId {
        self.surface
    }

    /// The complete image after applying source edits, with tightly packed rows.
    ///
    /// For [`Damage::Rectangles`], pixels outside the patches can differ from
    /// the input buffer.
    #[must_use]
    pub fn frame(&self) -> FrameView<'_> {
        self.prepared.frame.view()
    }

    /// Destination of the entire image, including for partial updates.
    #[must_use]
    pub const fn placement(&self) -> Placement {
        self.prepared.placement
    }

    /// The [surface background](crate::Surface::background) for this update,
    /// including any pending change. Custom encoders can pass this to
    /// [`FrameView::pixel_over`] when they need opaque RGB pixels.
    #[must_use]
    pub const fn background(&self) -> [u8; 3] {
        self.state.target.background
    }

    /// The source pixels to repaint, including any external invalidations.
    ///
    /// Returns [`Damage::Full`] or [`Damage::Rectangles`]. The encoder may
    /// redraw a larger area when placing the image on the terminal.
    #[must_use]
    pub fn damage(&self) -> Damage<'_> {
        self.prepared
            .rectangles
            .as_deref()
            .map_or(Damage::Full, Damage::Rectangles)
    }

    /// Maximum transfer size in bytes if the output buffer has no spare capacity.
    ///
    /// This is the smaller of the output limit and remaining working memory.
    /// Spare vector capacity and encoder scratch space also use working memory.
    #[must_use]
    pub fn output_budget(&self) -> usize {
        self.max_output.min(self.available)
    }

    /// Queue a complete transfer from a custom encoder, including any terminators.
    ///
    /// The stream commits the frame when [`SurfaceStream::advance`] or
    /// [`SurfaceStream::write_to`] accepts the last byte. Empty output commits
    /// immediately. A nonempty transfer counts as one command. Use
    /// [`Self::queue_output_with_commands`] to report a different count.
    ///
    /// See [`Damage::Rectangles`] for an example that sends raw pixel bytes.
    ///
    /// # Errors
    /// Returns [`LimitError`] and discards this update if the transfer length
    /// or its allocation capacity exceeds the corresponding stream budget.
    pub fn queue_output(self, bytes: Vec<u8>) -> Result<(), LimitError> {
        let commands = u64::from(!bytes.is_empty());
        self.queue_output_with_commands(bytes, commands)
    }

    /// Queue a complete transfer with the encoder's protocol command count.
    /// Short writes do not alter this count.
    ///
    /// # Errors
    /// As for [`Self::queue_output`]. No bytes are queued on error.
    pub fn queue_output_with_commands(
        self,
        bytes: Vec<u8>,
        commands: u64,
    ) -> Result<(), LimitError> {
        if bytes.len() > self.max_output {
            return Err(LimitError::OutputBytes);
        }

        if bytes.is_empty() {
            self.commit();
            return Ok(());
        }

        if bytes.capacity() > self.available {
            return Err(LimitError::WorkingBytes);
        }

        self.stats.encoded(bytes.len(), commands);
        let update = self.prepared.counters();
        // The immutable transfer now owns this repaint.
        // Any later request stays on the surface when the last byte is acknowledged.
        self.state.invalid = Invalidation::Clean;

        *self.output = Some(PendingOutput {
            transfer: Transfer::new(self.surface, bytes),
            destination: self.state.target,
            frame: self.prepared.frame,
            update,
        });

        Ok(())
    }

    /// Record a frame sent outside graphitty as the reference for future updates.
    ///
    /// Call this only after the writer accepts the complete transfer. The
    /// terminal may still be processing it. To let the stream handle short
    /// writes, call [`Self::queue_output`] before sending any bytes.
    pub fn commit(self) {
        self.stats.complete(self.prepared.counters());
        self.state.invalid = Invalidation::Clean;
        self.state.surface = self.state.target;
        self.state.committed = Some(self.prepared.frame);
    }
}

impl SurfaceStream {
    /// Prepare a frame for immediate encoding on an idle stream.
    ///
    /// Returns `None` if the frame needs no update. Otherwise, call
    /// [`Presentation::encode`] and [`Self::write_to`] as in the
    /// [crate example](crate#draw-a-frame). The caller can reuse the input buffers
    /// as soon as `present` returns.
    ///
    /// [`Damage`] determines which source pixels change. A backend without
    /// partial updates redraws the entire resulting image, including the
    /// unchanged pixels. [`Self::invalidate_region`] and [`Self::invalidate_surface`]
    /// request a repaint even when the source stays the same.
    ///
    /// # Errors
    ///
    /// Returns [`PresentError::OutputPending`] if any surface has pending bytes
    /// or is waiting for encoding. Use [`Self::submit`] to queue work while busy.
    /// Invalid placement, invalid damage rectangles and resource limits also
    /// return a [`PresentError`]. All rectangles must fit on all frames.
    pub fn present(
        &mut self,
        surface: SurfaceId,
        frame: FrameView<'_>,
        damage: Damage<'_>,
    ) -> Result<Option<Presentation<'_>>, PresentError> {
        self.submit(surface, frame, damage, Backpressure::Reject)?;
        self.next_presentation()
    }
}

impl FrameUpdate {
    fn counters(&self) -> UpdateStats {
        UpdateStats::new(self.frame.view().layout(), self.rectangles.as_deref())
    }

    pub(crate) fn prepare(
        previous: Option<FrameView<'_>>,
        frame: FrameView<'_>,
        damage: Damage<'_>,
        placement: Placement,
        max_regions: usize,
        state: &SurfaceState,
        available: usize,
    ) -> Result<Option<Self>, LimitError> {
        // A full repaint still respects the caller's explicit source patches.
        let max_regions = if state.invalid == Invalidation::Full {
            0
        } else {
            max_regions
        };
        let (source, patches, rectangles) = match (previous, damage) {
            (None, _) | (_, Damage::Full) => {
                check_snapshot(frame, 0, available)?;
                (frame, &[][..], None)
            }
            (Some(old), Damage::Rectangles(rects)) if !state.skipped => {
                if rects.is_empty() && state.invalid == Invalidation::Clean {
                    return Ok(None);
                }
                let regions = (max_regions != 0).then_some(rects);
                let room = check_snapshot(old, regions.map_or(0, <[_]>::len), available)?;
                let areas = if rects.is_empty() {
                    state.invalid.repaint(max_regions, room)
                } else {
                    regions.map(<[_]>::to_vec)
                };
                (old, rects, areas)
            }
            (Some(old), request) => {
                let forced = match request {
                    Damage::Rectangles(rects) => rects,
                    _ => &[],
                };
                let regions = match damage::compare(old, frame, forced, max_regions, available)? {
                    Plan::Unchanged if state.invalid == Invalidation::Clean => return Ok(None),
                    Plan::Unchanged => state
                        .invalid
                        .repaint(max_regions, check_snapshot(frame, 0, available)?),
                    Plan::Full => None,
                    Plan::Regions(regions) => Some(regions),
                };
                (frame, &[][..], regions)
            }
        };
        let mut image = Framebuffer::snapshot(source);
        for &rect in patches {
            image.patch(frame, rect);
        }

        Ok(Some(Self {
            reuse_from: None,
            frame: image,
            automatic: previous.is_some() && damage == Damage::Auto,
            placement,
            rectangles,
        }))
    }

    /// Fold explicit changes into the waiting image.
    pub(crate) fn merge(
        &mut self,
        frame: FrameView<'_>,
        rects: &[PixelRect],
        placement: Placement,
        available: usize,
    ) -> Result<SubmitOutcome, LimitError> {
        if !compatible(self.frame.view(), frame) || self.frame.view().palette() != frame.palette() {
            check_snapshot(frame, 0, available)?;
            *self = Self {
                reuse_from: None,
                frame: Framebuffer::snapshot(frame),
                automatic: false,
                placement,
                rectangles: None,
            };
            return Ok(SubmitOutcome::Replaced);
        }

        if rects.is_empty() {
            return Ok(SubmitOutcome::Unchanged);
        }

        self.reuse_from = None;
        self.automatic = false;

        for &rect in rects {
            self.frame.patch(frame, rect);
        }

        if let Some(existing) = &mut self.rectangles {
            let bounds = existing
                .iter()
                .chain(rects)
                .copied()
                .reduce(PixelRect::union);
            existing.clear();
            existing.extend(bounds);
        }

        Ok(SubmitOutcome::Replaced)
    }
}

pub(crate) fn compatible(old: FrameView<'_>, new: FrameView<'_>) -> bool {
    let prior = old.layout();
    let layout = new.layout();
    prior.width == layout.width && prior.height == layout.height && prior.format == layout.format
}
