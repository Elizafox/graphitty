mod removal;

use crate::invalidation::Invalidation;
use crate::output::{PendingOutput, Transfer};
use crate::presentation::FrameUpdate;
use crate::{
    FrameLayout, Framebuffer, LimitError, Limits, Requirement, SelectedBackend, Statistics,
};
use std::collections::VecDeque;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A rectangle of terminal cells, counted from zero at the top left.
///
/// Keep the entire rectangle inside the usable screen area. graphitty does
/// not know the terminal size or scrolling margins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellRect {
    /// First occupied column.
    pub column: usize,
    /// First occupied row.
    pub row: usize,
    /// Width in cells, including unused margins.
    pub columns: usize,
    /// Height in cells, including unused margins.
    pub rows: usize,
}

impl CellRect {
    // Only called for rectangles whose exclusive ends have been checked.
    pub(crate) const fn overlaps(self, other: Self) -> bool {
        self.column < other.column.strict_add(other.columns)
            && other.column < self.column.strict_add(self.columns)
            && self.row < other.row.strict_add(other.rows)
            && other.row < self.row.strict_add(self.rows)
    }
}

/// Dimensions of a single terminal cell in pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellMetrics {
    /// Horizontal pixels per cell, greater than zero.
    pub width: usize,
    /// Vertical pixels per cell, greater than zero.
    pub height: usize,
}

impl CellMetrics {
    pub(crate) const fn is_valid(self) -> bool {
        self.width != 0 && self.height != 0
    }
}

/// The pixel inset from the top-left corner of a surface's first cell.
///
/// Each inset must be smaller than the corresponding [`CellMetrics`]
/// dimension. The right and bottom edges stay fixed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PixelOffset {
    /// Pixels to skip from the left.
    pub x: usize,
    /// Pixels to skip from the top.
    pub y: usize,
}

/// Where to place the image along one axis after applying the inset and scale.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Alignment {
    /// Align to the left or top edge.
    Start,
    /// Centre the image, leaving any odd pixel of space at the right or bottom.
    Center,
    /// Align to the right or bottom edge.
    End,
}

impl Alignment {
    const fn inset(self, spare: usize) -> usize {
        match self {
            Self::Start => 0,
            Self::Center => spare / 2,
            Self::End => spare,
        }
    }
}

/// How to size an image inside its [`Surface`].
///
/// Without [`CellMetrics`], only [`Scale::Stretch`] with no inset is available.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scale {
    /// One destination pixel per source pixel. Reject oversized frames.
    Native,
    /// Preserve aspect ratio, rounding the unconstrained axis down
    /// to a whole pixel (at least one). Allows upscaling and downscaling.
    Fit,
    /// Fill both axes independently.
    Stretch,
    /// Largest uniform positive integer multiplier that fits. Never shrink.
    Integer,
}

/// How reliably the terminal confines graphics to the reserved cells.
///
/// [`Surface::confinement`] sets the application's requirement.
/// [`BackendCapabilities::confinement`](crate::BackendCapabilities::confinement)
/// describes the terminal's behaviour. In both modes, graphitty rejects
/// overlapping reservations and images that do not fit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confinement {
    /// Reject the surface unless the stream guarantees confinement.
    Strict,
    /// Allow drawing even when it may affect cells outside the reservation.
    BestEffort,
}

/// A rectangle of terminal cells reserved for one image at a time.
///
/// Register a surface with [`SurfaceStream::add_surface`]. For each frame,
/// the stream applies the inset, scales the image to the remaining space
/// and aligns it along each axis. The image can change size without changing
/// the reservation. Use [`SurfaceStream::reconfigure_surface`] to move or
/// resize the reservation itself.
///
/// # Example
///
/// Place a native-size SIXEL image at the top left of its reservation.
/// Aligning both axes to [`Alignment::Start`] keeps the origin on a cell
/// boundary. This terminal can draw at the cursor, but the application
/// hasn't checked scrolling or register isolation. Since [`Surface::new`]
/// requires strict confinement by default, the example explicitly accepts
/// [`Confinement::BestEffort`] on the surface too.
///
/// ```
/// use graphitty::{
///     Alignment, Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect,
///     ColourDepth, Confinement, Damage, FrameLayout, FrameView, PixelFormat,
///     PlacementSupport, Requirement, Scale, Surface, SurfaceStream,
/// };
///
/// let terminal = Capabilities {
///     cell_metrics: Some(CellMetrics { width: 8, height: 16 }),
///     sixel: Some(BackendCapabilities {
///         colour_depth: ColourDepth::Colours16,
///         placement: PlacementSupport::Cells,
///         partial_updates: false,
///         cleanup: false,
///         confinement: Confinement::BestEffort,
///     }),
///     ..Capabilities::default()
/// };
/// let backend = terminal.select(Backend::Sixel, &[Requirement::CellMetrics])?;
/// let mut stream = SurfaceStream::with_backend(backend)?;
/// let cells = CellRect { column: 1, row: 1, columns: 2, rows: 1 };
/// let mut surface = Surface::new(cells, Scale::Native);
/// surface.confinement = Confinement::BestEffort;
/// surface.horizontal = Alignment::Start;
/// surface.vertical = Alignment::Start;
/// let id = stream.add_surface(surface)?;
///
/// let layout = FrameLayout { width: 10, height: 10, stride: 10, format: PixelFormat::Gray8 };
/// let square = FrameView::new(layout, &[255; 100], None)?;
/// let mut output = Vec::new();
/// if let Some(update) = stream.present(id, square, Damage::Auto)? {
///     update.encode()?;
///     stream.write_to(&mut output)?;
/// }
/// assert_eq!(stream.statistics().transmitted, 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Surface {
    /// Cells reserved exclusively for this surface.
    pub cells: CellRect,
    /// Pixel inset applied before scaling.
    pub offset: PixelOffset,
    /// Sizing rule for incoming frames.
    pub scale: Scale,
    /// Placement of spare space along the horizontal axis.
    pub horizontal: Alignment,
    /// Placement of spare space along the vertical axis.
    pub vertical: Alignment,
    /// Opaque RGB colour behind transparent pixels. Defaults to black.
    ///
    /// Text backends and SIXEL blend pixels over this colour before reducing
    /// the colour depth. It also fills unused samples in partial text cells
    /// and determines which colour forms the dots in Braille.
    /// Kitty preserves the source alpha. This setting leaves the terminal's
    /// default background and unused margins alone.
    ///
    /// ```
    /// use graphitty::{CellRect, Scale, Surface};
    ///
    /// let cells = CellRect { column: 0, row: 0, columns: 16, rows: 8 };
    /// let mut surface = Surface::new(cells, Scale::Stretch);
    /// surface.background = [30, 30, 46];
    /// ```
    pub background: [u8; 3],
    /// Minimum isolation required from the stream.
    pub confinement: Confinement,
}

impl Surface {
    /// Centre the image on both axes with no inset and require [`Confinement::Strict`].
    #[must_use]
    pub fn new(cells: CellRect, scale: Scale) -> Self {
        Self {
            cells,
            offset: PixelOffset::default(),
            scale,
            horizontal: Alignment::Center,
            vertical: Alignment::Center,
            background: [0; 3],
            confinement: Confinement::Strict,
        }
    }
}

/// The full destination of one frame, as calculated by [`SurfaceStream::placement`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
    /// Whole-cell stretch when cell metrics are unknown.
    Cells(CellRect),
    /// Absolute terminal pixels from the top left.
    Pixels {
        /// Left edge in pixels.
        x: usize,
        /// Top edge in pixels.
        y: usize,
        /// Scaled image width in pixels.
        width: usize,
        /// Scaled image height in pixels.
        height: usize,
    },
}

/// A handle returned by [`SurfaceStream::add_surface`], valid only on the given
/// stream until [`SurfaceStream::remove_surface`] succeeds.
/// Registering the same cells again always produces a new handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SurfaceId {
    stream: usize,
    index: usize,
    generation: u64,
}

/// Failure to create a stream, reserve or release cells, or place a source frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SurfaceError {
    /// Registering or reconfiguring a surface would exceed a stream limit.
    Limit(LimitError),
    /// A Kitty ID range must be nonempty, exclude zero and use the Kitty backend.
    InvalidKittyRange,
    /// All IDs reserved by the host for this stream are in use.
    KittyIdsExhausted,
    /// The reservation has zero width or height.
    EmptySurface,
    /// The source has zero width or height.
    EmptySource,
    /// A reported cell dimension is zero.
    InvalidMetrics,
    /// Scaling or the requested inset requires known cell dimensions.
    MissingMetrics,
    /// The inset falls outside the first cell.
    InvalidOffset,
    /// The resolved image origin requires unsupported subcell positioning.
    UnsupportedPlacement,
    /// A destination coordinate is too large for `usize`.
    Overflow,
    /// The reservation intersects the indicated surface.
    Overlap(SurfaceId),
    /// The handle does not identify a surface on this stream.
    UnknownSurface,
    /// A visible or partially written image needs cleanup that the stream
    /// cannot perform.
    CleanupRequired,
    /// No unique surface identifier remains on this stream.
    SurfaceIdsExhausted,
    /// No unique stream identifier remains.
    StreamIdsExhausted,
    /// The stream cannot provide the requested isolation.
    CannotConfine,
    /// Native or integer scaling would exceed the available space.
    DoesNotFit,
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Limit(error) => return error.fmt(f),
            Self::InvalidKittyRange => "invalid ID range or non-Kitty backend",
            Self::KittyIdsExhausted => "Kitty identifier range exhausted",
            Self::EmptySurface => "surface needs at least one row and column",
            Self::EmptySource => "source dimensions must be nonzero",
            Self::InvalidMetrics => "cell dimensions must be nonzero",
            Self::MissingMetrics => "pixel placement requires cell metrics",
            Self::UnsupportedPlacement => "backend requires a cell-aligned image origin",
            Self::InvalidOffset => "pixel offset exceeds the first cell",
            Self::Overflow => "destination coordinates overflow usize",
            Self::Overlap(id) => return write!(f, "reservation overlaps surface {}", id.index),
            Self::UnknownSurface => "unknown surface",
            Self::CleanupRequired => "surface removal requires backend cleanup support",
            Self::SurfaceIdsExhausted => "surface identifiers exhausted",
            Self::StreamIdsExhausted => "stream identifiers exhausted",
            Self::CannotConfine => "stream cannot guarantee strict confinement",
            Self::DoesNotFit => "source cannot fit at the requested scale",
        })
    }
}

impl std::error::Error for SurfaceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Limit(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct SurfaceState {
    id: SurfaceId,
    removing: bool,
    pub(crate) kitty_id: Option<u32>,
    pub(crate) surface: Surface,
    pub(crate) target: Surface,
    pub(crate) committed: Option<Framebuffer>,
    pub(crate) waiting: Option<FrameUpdate>,
    pub(crate) skipped: bool,
    pub(crate) invalid: Invalidation,
}

/// The surfaces, frame history and pending output for one terminal connection.
///
/// Share a single stream between surfaces. Only one transfer can be in progress
/// at a time, so one surface's commands cannot interrupt another's.
///
/// * Start with [`half_blocks`](Self::half_blocks) for truecolour text or
///   [`with_backend`](Self::with_backend) for a selected backend. Call
///   [`present`](Self::present), [`encode`](crate::Presentation::encode),
///   and [`write_to`](Self::write_to) for each changed frame.
/// * If frames arrive faster than the writer can accept them, use
///   [`submit`](Self::submit) and [`next_presentation`](Self::next_presentation).
///   [`Backpressure`](crate::Backpressure) controls which frames wait.
/// * Use [`new`](Self::new) to calculate placement or supply your own encoder.
///   This constructor leaves the stream without a built-in backend.
///
/// # Example
///
/// Calculate the largest integer scale for a 160×144 image in 40×20 cells.
/// At 8×16 pixels per cell the available space is 320×320 pixels. Doubling
/// the image leaves 16 pixels above it and 16 below.
///
/// ```
/// use graphitty::{CellMetrics, CellRect, Confinement, FrameLayout, PixelFormat,
///                 Placement, Scale, Surface, SurfaceStream};
///
/// let cell = CellMetrics { width: 8, height: 16 };
/// let mut stream = SurfaceStream::new(Some(cell), Confinement::Strict)?;
/// let area = CellRect { column: 2, row: 1, columns: 40, rows: 20 };
/// let id = stream.add_surface(Surface::new(area, Scale::Integer))?;
/// let source = FrameLayout { width: 160, height: 144, stride: 480, format: PixelFormat::Rgb888 };
/// assert_eq!(
///     stream.placement(id, source)?,
///     Placement::Pixels { x: 16, y: 32, width: 320, height: 288 },
/// );
/// # Ok::<(), graphitty::SurfaceError>(())
/// ```
#[derive(Debug)]
pub struct SurfaceStream {
    id: usize,
    pub(crate) metrics: Option<CellMetrics>,
    confinement: Confinement,
    backend: Option<SelectedBackend>,
    kitty_ids: RangeInclusive<u32>,
    // Keep slot indices stable for other handles and their queued transfers.
    pub(crate) surfaces: Vec<Option<SurfaceState>>,
    next_generation: u64,
    pub(crate) limits: Limits,
    pub(crate) stats: Statistics,
    pub(crate) output: Option<PendingOutput>,
    // Write these after the current frame, before encoding another one.
    pub(crate) cleanups: VecDeque<Transfer>,
    pub(crate) ready: VecDeque<SurfaceId>,
}

impl SurfaceStream {
    /// Create a stream for placement calculations or a custom encoder.
    ///
    /// You can pass your own bytes to
    /// [`queue_output`](crate::Presentation::queue_output). Calling
    /// [`encode`](crate::Presentation::encode) on this stream returns
    /// [`NoBackend`](crate::EncodeError::NoBackend). To use a built-in
    /// encoder, construct the stream with [`Self::with_backend`].
    ///
    /// # Errors
    /// Returns [`SurfaceError`] for zero cell dimensions or exhausted stream IDs.
    pub fn new(
        metrics: Option<CellMetrics>,
        confinement: Confinement,
    ) -> Result<Self, SurfaceError> {
        // Keep handles distinct even after their original stream is dropped.
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

        if metrics.is_some_and(|cell| !cell.is_valid()) {
            return Err(SurfaceError::InvalidMetrics);
        }
        let id = NEXT_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| SurfaceError::StreamIdsExhausted)?;
        Ok(Self {
            id,
            metrics,
            confinement,
            backend: None,
            kitty_ids: 1..=u32::MAX,
            surfaces: Vec::new(),
            next_generation: 0,
            limits: Limits::default(),
            stats: Statistics::default(),
            output: None,
            cleanups: VecDeque::new(),
            ready: VecDeque::new(),
        })
    }

    /// Create a true-colour stream that draws two samples per cell with Unicode half-blocks.
    ///
    /// The terminal must support UTF-8, direct RGB foreground and background
    /// colours, absolute cursor positioning, and text replacement mode.
    /// The stream assumes [`Confinement::Strict`]. Each of `▀`, `▄`, and `█`
    /// must occupy one column, and line wrap must be delayed or disabled.
    /// Keep wide characters from crossing the surface boundary.
    ///
    /// Partial updates and cleanup are enabled. Cleanup uses the erase-character
    /// command (ECH) to blank cells with the default background. Redraw any
    /// text that was underneath the image.
    ///
    /// This constructor skips probing and leaves the cell size unknown.
    /// Use [`Scale::Stretch`] with no pixel offset. For other settings, use
    /// [`Capabilities::select`](crate::Capabilities::select) and [`Self::with_backend`].
    /// See the [half-block example](crate::guides::half_blocks#getting-started).
    ///
    /// # Errors
    /// Returns [`SurfaceError::StreamIdsExhausted`] if no stream ID remains.
    pub fn half_blocks() -> Result<Self, SurfaceError> {
        Self::with_backend(SelectedBackend::TRUECOLOUR_HALF_BLOCKS)
    }

    /// Use the selected backend's metrics, confinement, and placement support.
    /// Kitty uses the lowest free ID starting at 1. Use [`Self::with_kitty_ids`]
    /// when sharing the terminal with other graphics producers.
    ///
    /// # Errors
    /// Returns [`SurfaceError::StreamIdsExhausted`] if no stream ID remains.
    pub fn with_backend(backend: SelectedBackend) -> Result<Self, SurfaceError> {
        let mut stream = Self::new(backend.cell_metrics(), backend.features().confinement)?;
        stream.backend = Some(backend);
        Ok(stream)
    }

    /// Reserve a range of Kitty image and placement IDs for this stream.
    ///
    /// Each surface gets the lowest free number in the range for both IDs.
    /// After [`Self::remove_surface`], the number becomes available when
    /// the writer accepts any required cleanup.
    /// Keep the range separate from other streams and images, including
    /// resources left in the terminal after shutdown. Uploading to an existing
    /// image ID replaces its data and removes its placements. See the
    /// [example on `Capabilities`](crate::Capabilities#example).
    ///
    /// # Errors
    /// Returns [`SurfaceError::InvalidKittyRange`] for a non-Kitty backend,
    /// an empty range or zero ID. Otherwise as for [`Self::with_backend`].
    pub fn with_kitty_ids(
        backend: SelectedBackend,
        ids: RangeInclusive<u32>,
    ) -> Result<Self, SurfaceError> {
        if backend.backend() != crate::Backend::Kitty || ids.is_empty() || *ids.start() == 0 {
            return Err(SurfaceError::InvalidKittyRange);
        }
        let mut stream = Self::with_backend(backend)?;
        stream.kitty_ids = ids;
        Ok(stream)
    }

    /// Stable image and placement number, or `None` for other backends.
    ///
    /// # Errors
    /// Returns [`SurfaceError::UnknownSurface`] for a foreign or removed handle.
    pub fn kitty_id(&self, id: SurfaceId) -> Result<Option<u32>, SurfaceError> {
        Ok(self.state(id)?.kitty_id)
    }

    /// The selected protocol and features, or `None` for geometry-only streams.
    #[must_use]
    pub const fn backend(&self) -> Option<SelectedBackend> {
        self.backend
    }

    /// Reserve the entire rectangle, including any unused margins.
    ///
    /// The reservation lasts until the surface is moved; finish
    /// [removing it](Self::remove_surface), or finish the stream.
    /// Registration checks the reservation. [`Self::placement`] checks whether
    /// a particular frame fits inside it.
    ///
    /// # Errors
    /// Returns [`SurfaceError`] for invalid or overlapping geometry, missing
    /// cell metrics, unsupported confinement, or exhausted resources or IDs.
    pub fn add_surface(&mut self, surface: Surface) -> Result<SurfaceId, SurfaceError> {
        self.validate_surface(surface, None)?;
        let index = self
            .surfaces
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.surfaces.len());
        // A slot owns the same Kitty number each time it is occupied.
        let kitty = self.backend.map(SelectedBackend::backend) == Some(crate::Backend::Kitty);
        let kitty_id = if kitty {
            Some(
                self.kitty_ids
                    .clone()
                    .nth(index)
                    .ok_or(SurfaceError::KittyIdsExhausted)?,
            )
        } else {
            None
        };
        let id = SurfaceId {
            stream: self.id,
            index,
            generation: self.next_generation,
        };
        let next_generation = self
            .next_generation
            .checked_add(1)
            .ok_or(SurfaceError::SurfaceIdsExhausted)?;
        self.reserve_surface().map_err(SurfaceError::Limit)?;
        self.next_generation = next_generation;
        let state = SurfaceState {
            id,
            removing: false,
            kitty_id,
            surface,
            target: surface,
            committed: None,
            waiting: None,
            skipped: false,
            invalid: Invalidation::Clean,
        };
        if let Some(slot) = self.surfaces.get_mut(index) {
            *slot = Some(state);
        } else {
            self.surfaces.push(Some(state));
        }

        Ok(id)
    }

    pub(crate) fn validate_surface(
        &self,
        surface: Surface,
        except: Option<SurfaceId>,
    ) -> Result<(), SurfaceError> {
        let cells = surface.cells;
        if cells.columns == 0 || cells.rows == 0 {
            return Err(SurfaceError::EmptySurface);
        }

        let right = cells
            .column
            .checked_add(cells.columns)
            .ok_or(SurfaceError::Overflow)?;
        let bottom = cells
            .row
            .checked_add(cells.rows)
            .ok_or(SurfaceError::Overflow)?;
        if let Some(cell) = self.metrics {
            right
                .checked_mul(cell.width)
                .ok_or(SurfaceError::Overflow)?;
            bottom
                .checked_mul(cell.height)
                .ok_or(SurfaceError::Overflow)?;
            if surface.offset.x >= cell.width || surface.offset.y >= cell.height {
                return Err(SurfaceError::InvalidOffset);
            }
        } else if surface.scale != Scale::Stretch || surface.offset != PixelOffset::default() {
            return Err(SurfaceError::MissingMetrics);
        }

        if surface.confinement == Confinement::Strict && self.confinement != Confinement::Strict {
            return Err(SurfaceError::CannotConfine);
        }

        // A second move may be queued while the first is still in flight.
        // Protect all three reservations until their respective commit points.
        for state in self.surfaces.iter().flatten() {
            let id = state.id;
            if Some(id) == except {
                continue;
            }
            if state.surface.cells.overlaps(cells)
                || state.target.cells.overlaps(cells)
                || self.output.as_ref().is_some_and(|out| {
                    out.transfer.surface == id && out.destination.cells.overlaps(cells)
                })
            {
                return Err(SurfaceError::Overlap(id));
            }
        }

        Ok(())
    }

    /// Look up the committed reservation. A queued change becomes visible
    /// here once its complete transfer is accepted.
    ///
    /// # Errors
    /// Returns [`SurfaceError::UnknownSurface`] for a foreign or removed handle.
    pub fn surface(&self, id: SurfaceId) -> Result<&Surface, SurfaceError> {
        Ok(&self.state(id)?.surface)
    }

    pub(crate) fn state(&self, id: SurfaceId) -> Result<&SurfaceState, SurfaceError> {
        self.surfaces
            .get(id.index)
            .and_then(Option::as_ref)
            .filter(|state| state.id == id && !state.removing)
            .ok_or(SurfaceError::UnknownSurface)
    }

    pub(crate) fn last_committed(&self) -> Option<SurfaceId> {
        self.surfaces
            .iter()
            .flatten()
            .rfind(|state| state.committed.is_some())
            .map(|state| state.id)
    }

    pub(crate) fn presentation_slots(
        &mut self,
        id: SurfaceId,
    ) -> Result<
        (
            &mut SurfaceState,
            &mut Option<PendingOutput>,
            &mut Statistics,
        ),
        SurfaceError,
    > {
        let state = self
            .surfaces
            .get_mut(id.index)
            .and_then(Option::as_mut)
            .filter(|state| state.id == id && !state.removing)
            .ok_or(SurfaceError::UnknownSurface)?;

        Ok((state, &mut self.output, &mut self.stats))
    }

    // A transfer can outlive its public handle when removal is queued.
    pub(crate) fn finish_frame(&mut self, done: PendingOutput) -> Result<(), SurfaceError> {
        let id = done.transfer.surface;
        let state = self
            .surfaces
            .get_mut(id.index)
            .and_then(Option::as_mut)
            .filter(|state| state.id == id)
            .ok_or(SurfaceError::UnknownSurface)?;
        self.stats.complete(done.update);
        state.surface = done.destination;
        state.committed = Some(done.frame);
        Ok(())
    }

    /// Calculate where a frame of the given size would appear.
    ///
    /// This uses the latest requested reservation, including any pending
    /// [`Self::reconfigure_surface`]. [`Self::surface`] still reports the
    /// previous reservation until the transfer finishes.
    ///
    /// Centring a frame can put its origin between cell boundaries even
    /// with no inset. On a cell-aligned backend, use [`Alignment::Start`]
    /// on both axes with a zero inset to keep the origin aligned.
    ///
    /// # Errors
    /// Returns [`SurfaceError`] for a foreign or removed handle, empty source,
    /// an image that cannot fit at the requested scale, or an unsupported origin.
    pub fn placement(&self, id: SurfaceId, source: FrameLayout) -> Result<Placement, SurfaceError> {
        self.resolve(self.state(id)?.target, source)
    }

    pub(crate) fn resolve(
        &self,
        surface: Surface,
        source: FrameLayout,
    ) -> Result<Placement, SurfaceError> {
        let cells = surface.cells;
        if source.width == 0 || source.height == 0 {
            return Err(SurfaceError::EmptySource);
        }

        let Some(cell) = self.metrics else {
            return Ok(Placement::Cells(cells));
        };

        // Registration checked both far edges in pixels and the inset.
        let available_width = cells
            .columns
            .strict_mul(cell.width)
            .strict_sub(surface.offset.x);
        let available_height = cells
            .rows
            .strict_mul(cell.height)
            .strict_sub(surface.offset.y);
        let (width, height) = surface.scale.dimensions(
            source.width,
            source.height,
            available_width,
            available_height,
        )?;
        let x = cells
            .column
            .strict_mul(cell.width)
            .strict_add(surface.offset.x)
            .strict_add(surface.horizontal.inset(available_width.strict_sub(width)));
        let y = cells
            .row
            .strict_mul(cell.height)
            .strict_add(surface.offset.y)
            .strict_add(surface.vertical.inset(available_height.strict_sub(height)));
        // Alignment can introduce a subcell origin even with a zero inset,
        // or cancel an inset. Check the actual placement for this frame.
        if (!x.is_multiple_of(cell.width) || !y.is_multiple_of(cell.height))
            && self
                .backend
                .is_some_and(|backend| !backend.supports(Requirement::PixelOffsets))
        {
            return Err(SurfaceError::UnsupportedPlacement);
        }

        Ok(Placement::Pixels {
            x,
            y,
            width,
            height,
        })
    }
}

impl Scale {
    fn dimensions(
        self,
        w: usize,
        h: usize,
        max_w: usize,
        max_h: usize,
    ) -> Result<(usize, usize), SurfaceError> {
        // The source dimensions are nonzero. The limiting ratio bounds
        // both scaled dimensions by their corresponding destination lengths.
        match self {
            Self::Stretch => Ok((max_w, max_h)),
            Self::Native if w <= max_w && h <= max_h => Ok((w, h)),
            Self::Native => Err(SurfaceError::DoesNotFit),
            Self::Integer => {
                let factor = max_w.strict_div(w).min(max_h.strict_div(h));
                if factor == 0 {
                    return Err(SurfaceError::DoesNotFit);
                }

                Ok((w.strict_mul(factor), h.strict_mul(factor)))
            }
            Self::Fit => {
                // Cross products fit in u128 even for 64-bit dimensions.
                // Divide only the limiting product so the result fits usize.
                let by_width = (max_w as u128).strict_mul(h as u128);
                let by_height = (max_h as u128).strict_mul(w as u128);
                if by_width <= by_height {
                    Ok((max_w, (by_width.strict_div(w as u128) as usize).max(1)))
                } else {
                    Ok(((by_height.strict_div(h as u128) as usize).max(1), max_h))
                }
            }
        }
    }
}
