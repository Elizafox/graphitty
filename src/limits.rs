use crate::{
    FrameView, Framebuffer, PixelRect, SurfaceId, SurfaceStream, output::Transfer,
    surface::SurfaceState,
};
use std::fmt;

/// Resource limits shared by all surfaces on one [`SurfaceStream`].
///
/// A limit of zero allows none of that resource. For instance, setting
/// `max_damage_rectangles` to zero rejects nonempty explicit damage lists.
/// Automatic comparison still skips unchanged frames and sends changed
/// frames in full.
///
/// # Example
///
/// Allow two surfaces and up to 160 × 144 pixels per source frame.
/// The limit applies to the total pixel count, regardless of aspect ratio.
///
/// ```
/// use graphitty::{Confinement, Limits, SurfaceStream};
///
/// let mut stream = SurfaceStream::new(None, Confinement::Strict)?;
/// stream.set_limits(Limits {
///     max_surfaces: 2,
///     max_frame_pixels: 160 * 144,
///     ..stream.limits()
/// })?;
///
/// assert_eq!(stream.limits().max_frame_pixels, 23_040);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// Maximum number of simultaneously registered surfaces. Defaults to 64.
    pub max_surfaces: usize,
    /// Maximum source width times height. Defaults to 16,777,216 pixels.
    pub max_frame_pixels: usize,
    /// Maximum explicit rectangles per submission and retained per update.
    /// Defaults to 4096.
    pub max_damage_rectangles: usize,
    /// Maximum size of a complete encoded transfer. Defaults to 64 MiB.
    pub max_output_bytes: usize,
    /// Maximum heap storage, including old and new frames during replacement
    /// and temporary encoder buffers. Defaults to 256 MiB. See
    /// [`SurfaceStream::working_bytes`] for the amount currently held.
    pub max_working_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_surfaces: 64,
            max_frame_pixels: 1 << 24,
            max_damage_rectangles: 4096,
            max_output_bytes: 64 << 20,
            max_working_bytes: 256 << 20,
        }
    }
}

/// Resource that would exceed its configured limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LimitError {
    /// Too many registered surfaces.
    Surfaces,
    /// Source pixel count exceeds the per-frame maximum.
    FramePixels,
    /// Too many source damage rectangles.
    DamageRectangles,
    /// Encoded transfer exceeds the output byte maximum.
    OutputBytes,
    /// Insufficient space in the shared working budget.
    WorkingBytes,
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Surfaces => "surface count limit exceeded",
            Self::FramePixels => "frame pixel limit exceeded",
            Self::DamageRectangles => "damage rectangle limit exceeded",
            Self::OutputBytes => "encoded output byte limit exceeded",
            Self::WorkingBytes => "stream working memory limit exceeded",
        })
    }
}

impl std::error::Error for LimitError {}

impl Limits {
    pub(crate) const fn check_frame(
        self,
        frame: FrameView<'_>,
        rectangles: usize,
    ) -> Result<(), LimitError> {
        let layout = frame.layout();
        if layout.width.strict_mul(layout.height) > self.max_frame_pixels {
            return Err(LimitError::FramePixels);
        }

        if rectangles > self.max_damage_rectangles {
            return Err(LimitError::DamageRectangles);
        }

        Ok(())
    }
}

/// Snapshot allocations are packed. Charge both old and new storage until
/// replacement succeeds, including any temporary overlap in damage metadata.
pub(crate) fn check_snapshot(
    frame: FrameView<'_>,
    rectangles: usize,
    available: usize,
) -> Result<usize, LimitError> {
    let layout = frame.layout();
    let pixels = layout
        .width
        .strict_mul(layout.height)
        .strict_mul(layout.format.bytes_per_pixel());
    let palette = frame.palette().map_or(0, size_of_val);
    available
        .checked_sub(pixels)
        .and_then(|rest| rest.checked_sub(palette))
        .and_then(|rest| rest.checked_sub(rectangles.checked_mul(size_of::<PixelRect>())?))
        .ok_or(LimitError::WorkingBytes)
}

impl SurfaceStream {
    /// Current limits, initially [`Limits::default`].
    #[must_use]
    pub const fn limits(&self) -> Limits {
        self.limits
    }

    /// Change limits without evicting accepted work.
    ///
    /// # Errors
    /// Returns [`LimitError`] and leaves the old limits intact if any retained
    /// allocation, image or transfer exceeds the proposed limits.
    pub fn set_limits(&mut self, limits: Limits) -> Result<(), LimitError> {
        if self.surfaces.iter().flatten().count() > limits.max_surfaces {
            return Err(LimitError::Surfaces);
        }

        for state in self.surfaces.iter().flatten() {
            if let Some(frame) = &state.committed {
                limits.check_frame(frame.view(), 0)?;
            }
            if let Some(update) = &state.waiting {
                limits.check_frame(
                    update.frame.view(),
                    update.rectangles.as_ref().map_or(0, Vec::len),
                )?;
            }
        }

        if let Some(output) = &self.output {
            limits.check_frame(output.frame.view(), 0)?;
            if output.transfer.bytes.len() > limits.max_output_bytes {
                return Err(LimitError::OutputBytes);
            }
        }

        if self
            .cleanups
            .iter()
            .any(|cleanup| cleanup.bytes.len() > limits.max_output_bytes)
        {
            return Err(LimitError::OutputBytes);
        }

        if self.working_bytes() > limits.max_working_bytes {
            return Err(LimitError::WorkingBytes);
        }

        self.limits = limits;
        Ok(())
    }

    /// Heap capacity currently held by the stream, in bytes.
    ///
    /// This counts surface and queue storage, packed pixels, palettes, damage
    /// rectangles, and the full output allocation until the last byte is written.
    /// It excludes allocator overhead, inline fields, and the application's
    /// buffers and writer. Temporary encoder buffers count against the limit
    /// while in use but have been freed by the time you can call this method.
    /// Removing a surface retains its slot and queue capacity for reuse.
    #[must_use]
    pub fn working_bytes(&self) -> usize {
        let mut bytes = self
            .surfaces
            .capacity()
            .strict_mul(size_of::<Option<SurfaceState>>())
            .strict_add(self.ready.capacity().strict_mul(size_of::<SurfaceId>()))
            .strict_add(self.cleanups.capacity().strict_mul(size_of::<Transfer>()));
        for state in self.surfaces.iter().flatten() {
            bytes = bytes.strict_add(state.committed.as_ref().map_or(0, Framebuffer::heap_bytes));
            if let Some(update) = &state.waiting {
                bytes = bytes.strict_add(update.frame.heap_bytes());
                if let Some(rects) = &update.rectangles {
                    bytes = bytes.strict_add(rects.capacity().strict_mul(size_of::<PixelRect>()));
                }
            }
        }

        if let Some(output) = &self.output {
            bytes = bytes
                .strict_add(output.frame.heap_bytes())
                .strict_add(output.transfer.bytes.capacity());
        }
        for cleanup in &self.cleanups {
            bytes = bytes.strict_add(cleanup.bytes.capacity());
        }

        bytes
    }

    pub(crate) fn available_bytes(&self) -> usize {
        self.limits
            .max_working_bytes
            .strict_sub(self.working_bytes())
    }

    pub(crate) fn reserve_surface(&mut self) -> Result<(), LimitError> {
        let count = self.surfaces.iter().flatten().count();
        if count >= self.limits.max_surfaces {
            return Err(LimitError::Surfaces);
        }
        if count < self.surfaces.len() {
            // The vacant slot already has room in each queue.
            return Ok(());
        }

        // A surface can have one waiting frame and can be removed only
        // once. Neither queue should grow after the encoding budget check.
        let cleanup = self
            .backend()
            .is_some_and(|backend| backend.features().cleanup);
        let mut needed = size_of::<Option<SurfaceState>>().strict_add(size_of::<SurfaceId>());
        if cleanup {
            needed = needed.strict_add(size_of::<Transfer>());
        }
        if self.available_bytes() < needed {
            return Err(LimitError::WorkingBytes);
        }

        self.surfaces
            .try_reserve_exact(1)
            .map_err(|_| LimitError::WorkingBytes)?;

        if cleanup {
            self.cleanups
                .try_reserve_exact(count.strict_add(1).strict_sub(self.cleanups.len()))
                .map_err(|_| LimitError::WorkingBytes)?;
        }

        self.ready
            .try_reserve_exact(count.strict_add(1).strict_sub(self.ready.len()))
            .map_err(|_| LimitError::WorkingBytes)
    }
}
