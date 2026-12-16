use crate::{CellMetrics, Confinement};
use std::fmt;

/// The rendering protocol for a [`SurfaceStream`](crate::SurfaceStream).
///
/// Use [`Capabilities::select`] for one backend or
/// [`Capabilities::select_preferred`] for an ordered list. The only text
/// backend tried by [`Capabilities::select_auto`] is [`Self::HalfBlocks`].
/// All backends use absolute cursor positions. Keep other writes out
/// of the stream until each transfer finishes, then restore the cursor if needed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    /// Unicode block characters with ANSI foreground and background colours.
    ///
    /// Each cell shows two vertically adjacent samples blended over
    /// [`Surface::background`](crate::Surface::background). Use a cell-aligned
    /// origin, single-column glyphs, and delayed or disabled line wrap.
    /// See the [half-block guide](crate::guides::half_blocks).
    HalfBlocks,

    /// Four samples per cell in a 2×2 grid of Unicode quadrants.
    /// See the [quadrant guide](crate::guides::quadrants).
    Quadrants,

    /// Six samples per cell in a 2×3 grid of Unicode sextants.
    /// See the [sextant guide](crate::guides::sextants).
    Sextants,

    /// Eight samples per cell in a 2×4 grid of Unicode octants.
    /// See the [octant guide](crate::guides::octants).
    Octants,

    /// Eight dots per cell in a 2×4 Braille pattern. Best for monochrome
    /// line art on a uniform background. See the [Braille guide](crate::guides::braille).
    Braille,

    /// One sample per cell, drawn with an ASCII space and an ANSI background
    /// colour. See the [coloured spaces guide](crate::guides::coloured_spaces).
    ColouredSpaces,

    /// Kitty graphics with direct RGB or RGBA uploads.
    ///
    /// Preserves straight alpha. Requires placement IDs and the `C=1` cursor
    /// policy. Reserve image IDs with
    /// [`SurfaceStream::with_kitty_ids`](crate::SurfaceStream::with_kitty_ids)
    /// when sharing a terminal. See the [Kitty guide](crate::guides::kitty).
    Kitty,

    /// SIXEL graphics with a palette of 16 or 256 registers.
    ///
    /// Requires [`CellMetrics`] and a cell-aligned origin. Pixels blend over
    /// [`Surface::background`](crate::Surface::background). Check scrolling
    /// margins and register isolation in the [SIXEL guide](crate::guides::sixel)
    /// before requesting strict confinement.
    Sixel,
}

impl Backend {
    /// Number of samples across and down a text cell. Kitty and SIXEL
    /// address pixels directly and return `None`.
    ///
    /// With [stretch scaling](crate::Scale::Stretch), multiply these values
    /// by the surface's columns and rows to get the sampling resolution.
    #[must_use]
    pub const fn samples_per_cell(self) -> Option<(usize, usize)> {
        match self {
            Self::ColouredSpaces => Some((1, 1)),
            Self::HalfBlocks => Some((1, 2)),
            Self::Quadrants => Some((2, 2)),
            Self::Sextants => Some((2, 3)),
            Self::Octants | Self::Braille => Some((2, 4)),
            Self::Kitty | Self::Sixel => None,
        }
    }
}

/// Colour depth available to a backend, ordered from 16 colours to true colour.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ColourDepth {
    /// The base 16 terminal colours.
    Colours16,
    /// A palette of 256 colours.
    Colours256,
    /// Direct RGB with eight bits per channel.
    TrueColour,
}

/// Where the top-left pixel of an image can fall within a terminal cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlacementSupport {
    /// Origins must lie on cell boundaries.
    Cells,
    /// Origins may lie inside a cell.
    PixelOffsets,
}

/// Features a given terminal supports for one [`Backend`].
///
/// Set these fields to match the current terminal settings. A successful
/// [`Probe`](crate::Probe) alone cannot establish that partial updates,
/// cleanup, or strict confinement will work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackendCapabilities {
    /// Highest available colour depth.
    pub colour_depth: ColourDepth,
    /// Supported image origins.
    pub placement: PlacementSupport,
    /// Whether the terminal can repaint part of an existing image.
    ///
    /// Kitty requires root frame edits (`a=f,r=1`) with pixel replacement
    /// (`X=1`). SIXEL requires cursor-relative drawing, preservation of unset
    /// bits, and colour registers that leave earlier images unchanged.
    pub partial_updates: bool,
    /// Whether graphitty can erase visible graphics on a move, resize,
    /// [surface removal](crate::SurfaceStream::remove_surface), or
    /// [`Clear`](crate::ShutdownMode::Clear). See
    /// [SIXEL cleanup](crate::guides::sixel#moving-and-clearing) for the
    /// erasure and wrapping requirements on SIXEL terminals. A terminal
    /// can remove a Kitty placement and still retain its image data.
    pub cleanup: bool,
    /// How reliably drawing stays inside the reserved cells. For strict
    /// SIXEL confinement, check scrolling margins and register isolation.
    pub confinement: Confinement,
}

/// The terminal's cell size and the features available for each protocol.
///
/// [`Capabilities::default`] starts with every protocol unavailable.
/// [`select`](Self::select) checks one protocol. [`select_auto`](Self::select_auto)
/// and [`select_preferred`](Self::select_preferred) try several in order.
/// All three use only this report. Probing is optional and stays with the caller.
///
/// # Example
///
/// This application reserves Kitty IDs 100 through 109. It requires cleanup
/// and leaves frame editing disabled.
///
/// ```
/// use graphitty::{
///     Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
///     PlacementSupport, Requirement, Scale, Surface, SurfaceStream,
/// };
///
/// let terminal = Capabilities {
///     kitty: Some(BackendCapabilities {
///         colour_depth: ColourDepth::TrueColour,
///         placement: PlacementSupport::Cells,
///         partial_updates: false,
///         cleanup: true,
///         confinement: Confinement::Strict,
///     }),
///     ..Capabilities::default()
/// };
///
/// let backend = terminal.select(Backend::Kitty, &[Requirement::Cleanup])?;
/// assert!(!backend.supports(Requirement::PartialUpdates));
///
/// let mut stream = SurfaceStream::with_kitty_ids(backend, 100..=109)?;
/// let cells = CellRect { column: 2, row: 1, columns: 8, rows: 4 };
/// let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
///
/// assert_eq!(stream.kitty_id(id)?, Some(100));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    /// Physical cell dimensions shared by all protocols, if known.
    pub cell_metrics: Option<CellMetrics>,
    /// Unicode half-blocks. The default text fallback for automatic selection.
    pub half_blocks: Option<BackendCapabilities>,
    /// Single-column Unicode quadrant glyphs.
    pub quadrants: Option<BackendCapabilities>,
    /// Single-column Unicode sextant glyphs.
    pub sextants: Option<BackendCapabilities>,
    /// Single-column Unicode octant glyphs.
    pub octants: Option<BackendCapabilities>,
    /// Single-column Unicode Braille patterns.
    pub braille: Option<BackendCapabilities>,
    /// ASCII spaces with ANSI background colours.
    pub coloured_spaces: Option<BackendCapabilities>,
    /// Kitty graphics support.
    pub kitty: Option<BackendCapabilities>,
    /// SIXEL graphics support.
    pub sixel: Option<BackendCapabilities>,
}

/// A mandatory property of the selected configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Requirement {
    /// Accept this depth or any higher depth.
    MinimumColourDepth(ColourDepth),
    /// Require known cell dimensions in pixels.
    CellMetrics,
    /// Require both subcell placement and known cell dimensions.
    PixelOffsets,
    /// Require subregion updates.
    PartialUpdates,
    /// Require removal of visible output. The terminal may retain image data.
    Cleanup,
    /// Require guaranteed isolation of owned regions.
    StrictConfinement,
}

/// Failure to select the requested backend from a terminal report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapabilityError {
    /// At least one reported cell dimension is zero.
    InvalidMetrics,
    /// The application supplied no report for the requested protocol.
    Unavailable(Backend),
    /// The selected report cannot satisfy a requirement.
    Unsupported {
        /// Protocol requested by the application.
        backend: Backend,
        /// First required feature missing from the report.
        requirement: Requirement,
    },
}

impl fmt::Display for CapabilityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMetrics => f.write_str("cell dimensions must be nonzero"),
            Self::Unavailable(backend) => write!(f, "no capabilities reported for {backend:?}"),
            Self::Unsupported {
                backend,
                requirement,
            } => {
                write!(f, "{backend:?} does not satisfy {requirement:?}")
            }
        }
    }
}

impl std::error::Error for CapabilityError {}

/// Failure to choose a backend with [`Capabilities::select_auto`] or
/// [`Capabilities::select_preferred`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectionError {
    /// The caller supplied an empty list of backends.
    EmptyPreferences,
    /// A zero cell dimension invalidates the metrics shared by all backends.
    InvalidMetrics,
    /// The first failure for each distinct backend, in preference order.
    NoMatch(Vec<CapabilityError>),
}

impl fmt::Display for SelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPreferences => f.write_str("no backends requested"),
            Self::InvalidMetrics => CapabilityError::InvalidMetrics.fmt(f),
            Self::NoMatch(errors) => {
                f.write_str("no suitable backend (")?;
                for (index, error) in errors.iter().enumerate() {
                    if index != 0 {
                        f.write_str(", ")?;
                    }

                    error.fmt(f)?;
                }

                f.write_str(")")
            }
        }
    }
}

impl std::error::Error for SelectionError {}

/// The protocol, features, and optional cell size chosen for one stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectedBackend {
    backend: Backend,
    features: BackendCapabilities,
    cell_metrics: Option<CellMetrics>,
    #[cfg(feature = "kitty-compression")]
    pub(crate) compression: crate::Compression,
}

impl Capabilities {
    /// Check the requirements in order and return the selected configuration.
    ///
    /// This checks the supplied feature flags. A particular image can still
    /// fail placement or encoding. For SIXEL, include [`Requirement::CellMetrics`]
    /// to catch a missing cell size here.
    ///
    /// # Errors
    /// Returns [`CapabilityError`] for a missing report, invalid cell size, or
    /// the first unmet requirement.
    pub fn select(
        &self,
        backend: Backend,
        requirements: &[Requirement],
    ) -> Result<SelectedBackend, CapabilityError> {
        self.report(backend)?.require(requirements)
    }

    fn report(&self, backend: Backend) -> Result<SelectedBackend, CapabilityError> {
        let features = match backend {
            Backend::HalfBlocks => self.half_blocks,
            Backend::Quadrants => self.quadrants,
            Backend::Sextants => self.sextants,
            Backend::Octants => self.octants,
            Backend::Braille => self.braille,
            Backend::ColouredSpaces => self.coloured_spaces,
            Backend::Kitty => self.kitty,
            Backend::Sixel => self.sixel,
        }
        .ok_or(CapabilityError::Unavailable(backend))?;
        if self.cell_metrics.is_some_and(|cell| !cell.is_valid()) {
            return Err(CapabilityError::InvalidMetrics);
        }

        Ok(SelectedBackend {
            backend,
            features,
            cell_metrics: self.cell_metrics,
            #[cfg(feature = "kitty-compression")]
            compression: crate::Compression::Disabled,
        })
    }

    /// Try Kitty, SIXEL, and Unicode half-blocks in that order.
    ///
    /// The first backend that meets every requirement wins. Use
    /// [`Requirement::StrictConfinement`] for the default [`Surface`](crate::Surface)
    /// settings. See [`select_preferred`](Self::select_preferred) for encoder
    /// limits, custom ordering, and other text backends.
    ///
    /// # Example
    ///
    /// This terminal can draw SIXEL images, but only text can be erased
    /// reliably. An application that clears the screen area on exit asks
    /// for [`Requirement::Cleanup`].
    ///
    /// ```
    /// use graphitty::{
    ///     Backend, BackendCapabilities, Capabilities, CellMetrics, ColourDepth,
    ///     Confinement, PlacementSupport, Requirement, SurfaceStream,
    /// };
    ///
    /// let text = BackendCapabilities {
    ///     colour_depth: ColourDepth::Colours256,
    ///     placement: PlacementSupport::Cells,
    ///     partial_updates: false,
    ///     cleanup: true,
    ///     confinement: Confinement::Strict,
    /// };
    /// let terminal = Capabilities {
    ///     cell_metrics: Some(CellMetrics { width: 8, height: 16 }),
    ///     half_blocks: Some(text),
    ///     sixel: Some(BackendCapabilities { cleanup: false, ..text }),
    ///     ..Capabilities::default()
    /// };
    ///
    /// assert_eq!(terminal.select_auto(&[])?.backend(), Backend::Sixel);
    ///
    /// let backend = terminal.select_auto(&[Requirement::Cleanup])?;
    /// assert_eq!(backend.backend(), Backend::HalfBlocks);
    ///
    /// let stream = SurfaceStream::with_backend(backend)?;
    /// # assert_eq!(stream.backend(), Some(backend));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Returns [`SelectionError`] for invalid cell dimensions or if no
    /// backend qualifies.
    pub fn select_auto(
        &self,
        requirements: &[Requirement],
    ) -> Result<SelectedBackend, SelectionError> {
        self.select_preferred(
            &[Backend::Kitty, Backend::Sixel, Backend::HalfBlocks],
            requirements,
        )
    }

    /// Try only the listed backends, in order, until one meets every requirement.
    ///
    /// Like [`select_auto`](Self::select_auto), this accounts for the limits
    /// of the built-in encoders. SIXEL needs cell metrics and supports up to
    /// 256 colours. Only Kitty supports pixel offsets. The returned features
    /// reflect those limits even if the terminal reports more.
    ///
    /// Selection happens before creating the stream. A later placement or
    /// encoding error never switches the stream to another backend.
    ///
    /// ```
    /// # use graphitty::{Backend, Capabilities, Requirement, SelectedBackend, SelectionError};
    /// # fn choose(terminal: &Capabilities) -> Result<SelectedBackend, SelectionError> {
    /// // Prefer text and leave SIXEL out of the search.
    /// let order = [Backend::HalfBlocks, Backend::Kitty];
    /// let backend = terminal.select_preferred(&order, &[Requirement::StrictConfinement])?;
    /// # Ok(backend)
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`SelectionError`] for an empty list, invalid cell dimensions,
    /// or if every candidate fails. Repeated backends appear only once in
    /// the error.
    pub fn select_preferred(
        &self,
        preferences: &[Backend],
        requirements: &[Requirement],
    ) -> Result<SelectedBackend, SelectionError> {
        if preferences.is_empty() {
            return Err(SelectionError::EmptyPreferences);
        }

        let mut errors = Vec::new();
        for &backend in preferences {
            let candidate = self.report(backend).and_then(|mut selected| {
                if backend != Backend::Kitty {
                    selected.features.placement = PlacementSupport::Cells;
                }
                if backend == Backend::Sixel {
                    selected.features.colour_depth =
                        selected.features.colour_depth.min(ColourDepth::Colours256);
                }
                selected.require(requirements)
            });
            let error = match candidate {
                Ok(_) if backend == Backend::Sixel && self.cell_metrics.is_none() => {
                    CapabilityError::Unsupported {
                        backend,
                        requirement: Requirement::CellMetrics,
                    }
                }
                Ok(selected) => return Ok(selected),
                Err(CapabilityError::InvalidMetrics) => return Err(SelectionError::InvalidMetrics),
                Err(error) => error,
            };

            if !errors.contains(&error) {
                errors.push(error);
            }
        }

        Err(SelectionError::NoMatch(errors))
    }
}

impl SelectedBackend {
    pub(crate) const TRUECOLOUR_HALF_BLOCKS: Self = Self {
        backend: Backend::HalfBlocks,
        features: BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: true,
            cleanup: true,
            confinement: Confinement::Strict,
        },
        cell_metrics: None,
        #[cfg(feature = "kitty-compression")]
        compression: crate::Compression::Disabled,
    };

    /// Allow lossless compression of Kitty uploads and root frame edits.
    ///
    /// Requires the `kitty-compression` Cargo feature. Enable this only if
    /// the terminal accepts `o=z`. The [probe](crate::Probe) checks a plain
    /// RGB upload. Other backends ignore this setting, so you can use it
    /// after [automatic selection](Capabilities::select_auto).
    #[cfg(feature = "kitty-compression")]
    #[must_use]
    pub const fn with_kitty_compression(mut self, compression: crate::Compression) -> Self {
        if matches!(self.backend, Backend::Kitty) {
            self.compression = compression;
        }
        self
    }

    fn require(self, requirements: &[Requirement]) -> Result<Self, CapabilityError> {
        for &requirement in requirements {
            if !self.supports(requirement) {
                return Err(CapabilityError::Unsupported {
                    backend: self.backend,
                    requirement,
                });
            }
        }

        Ok(self)
    }

    /// The protocol chosen for the stream.
    #[must_use]
    pub const fn backend(self) -> Backend {
        self.backend
    }

    /// Features of the selected backend, including those not required at selection.
    #[must_use]
    pub const fn features(self) -> BackendCapabilities {
        self.features
    }

    /// Cell dimensions at selection time.
    #[must_use]
    pub const fn cell_metrics(self) -> Option<CellMetrics> {
        self.cell_metrics
    }

    /// Check an additional requirement against the same snapshot.
    #[must_use]
    pub fn supports(self, requirement: Requirement) -> bool {
        match requirement {
            Requirement::MinimumColourDepth(depth) => self.features.colour_depth >= depth,
            Requirement::CellMetrics => self.cell_metrics.is_some(),
            Requirement::PixelOffsets => {
                self.cell_metrics.is_some()
                    && self.features.placement == PlacementSupport::PixelOffsets
            }
            Requirement::PartialUpdates => self.features.partial_updates,
            Requirement::Cleanup => self.features.cleanup,
            Requirement::StrictConfinement => self.features.confinement == Confinement::Strict,
        }
    }
}
