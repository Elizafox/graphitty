//! Finish any partially written command before handing the terminal back from the library.

use crate::{
    Backend, EncodeError, LimitError, Limits, PresentError, Statistics, SurfaceId, SurfaceStream,
    kitty, output::PendingOutput, sixel, text,
};
use std::{collections::VecDeque, fmt, io};

/// What [`SurfaceStream::shutdown`] should do with pending frames and visible images.
///
/// All modes finish a transfer once the writer has accepted its first byte.
/// Only [`ShutdownMode::Preserve`] sends frames that have yet to start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShutdownMode {
    /// Finish encoded and waiting presentations in order. Leave images
    /// visible. Waiting work needs a built-in encoder.
    Preserve,
    /// Discard frames that have yet to start. Finish any partial transfer,
    /// then remove visible images. Requires backend cleanup support.
    Clear,
    /// Finish only the transfer already started. Discard waiting frames
    /// and send no cleanup commands.
    Detach,
}

/// Failure while preparing or writing shutdown output.
#[derive(Debug)]
pub enum ShutdownError {
    /// The selected backend cannot remove owned graphics.
    CleanupUnsupported(Backend),
    /// A waiting presentation or committed placement could not be resolved.
    Presentation(PresentError),
    /// A transfer could not be encoded within the current configuration.
    Encode(EncodeError),
    /// The writer failed or made no progress.
    Io(io::Error),
}

impl fmt::Display for ShutdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CleanupUnsupported(backend) => write!(f, "cleanup unavailable for {backend:?}"),
            Self::Presentation(error) => error.fmt(f),
            Self::Encode(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ShutdownError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CleanupUnsupported(_) => None,
            Self::Presentation(error) => Some(error),
            Self::Encode(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

/// The output still to send after [`SurfaceStream::shutdown`].
///
/// Call [`write_to`](Self::write_to) or use [`pending_bytes`](Self::pending_bytes)
/// and [`advance`](Self::advance) until no bytes remain. Dropping this value
/// performs no I/O. Abandoning a partially written command can cause the
/// terminal to interpret later text as part of that command.
#[must_use = "finish shutdown with write_to or pending_bytes and advance"]
#[derive(Debug)]
pub struct Shutdown {
    stream: SurfaceStream,
    mode: ShutdownMode,
}

impl SurfaceStream {
    /// Stop accepting frames and prepare to finish the stream.
    ///
    /// First call [`Self::advance`] for any bytes you wrote manually. The
    /// stream uses that count to decide whether a transfer has started.
    /// `shutdown` itself writes nothing. Finish the returned [`Shutdown`]
    /// on the same connection.
    ///
    /// [`ShutdownMode::Preserve`] and [`ShutdownMode::Detach`] leave visible
    /// images and terminal resources in place. With a custom encoder,
    /// encode any waiting frames before `Preserve` and handle cleanup yourself.
    ///
    /// [`ShutdownMode::Clear`] requires cleanup support for visible images.
    /// Kitty deletes each owned image and placement and requests release of
    /// the image data. Scrollback may retain references. Text backends and
    /// SIXEL blank occupied cells with the default background. Your application
    /// must redraw any underlying text, place the cursor and flush the writer.
    ///
    /// # Example
    ///
    /// Even `Detach` finishes a command that has already started. Here the
    /// writer has accepted the escape byte of a text colour reset.
    ///
    /// ```
    /// use graphitty::ShutdownMode;
    ///
    /// # use graphitty::{CellRect, Confinement, Damage, FrameLayout, FrameView,
    /// #     PixelFormat, Scale, Surface, SurfaceStream};
    /// # let mut stream = SurfaceStream::new(None, Confinement::Strict)?;
    /// # let cells = CellRect { column: 0, row: 0, columns: 1, rows: 1 };
    /// # let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
    /// # let layout = FrameLayout { width: 1, height: 1, stride: 1, format: PixelFormat::Gray8 };
    /// # let frame = FrameView::new(layout, &[0], None)?;
    /// # if let Some(update) = stream.present(id, frame, Damage::Full)? {
    /// #     update.queue_output(b"\x1b[0m".to_vec())?;
    /// # }
    /// assert_eq!(stream.pending_bytes(), b"\x1b[0m");
    ///
    /// let mut output = vec![0x1b];
    /// stream.advance(1)?;
    ///
    /// let mut shutdown = stream.shutdown(ShutdownMode::Detach);
    ///
    /// assert_eq!(shutdown.pending_bytes()?, b"[0m");
    ///
    /// shutdown.write_to(&mut output)?;
    ///
    /// assert_eq!(output, b"\x1b[0m");
    /// assert!(shutdown.pending_bytes()?.is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn shutdown(mut self, mode: ShutdownMode) -> Shutdown {
        if mode != ShutdownMode::Preserve {
            self.ready = VecDeque::new();
            for state in self.surfaces.iter_mut().flatten() {
                state.waiting = None;
            }

            if self.output.as_ref().is_some_and(|out| !out.started()) {
                self.output = None;
            }
        }

        Shutdown { stream: self, mode }
    }
}

impl Shutdown {
    /// Return unsent suffix, preparing another transfer if necessary.
    /// An empty slice means shutdown is complete. Repeated calls without
    /// advancing return the same bytes.
    ///
    /// # Errors
    /// Returns [`ShutdownError`] if a frame or cleanup command cannot be
    /// encoded or the backend lacks cleanup support. After a limit error,
    /// call [`Self::set_limits`] and retry.
    pub fn pending_bytes(&mut self) -> Result<&[u8], ShutdownError> {
        while self.stream.output.is_none() {
            match self.mode {
                ShutdownMode::Preserve if self.stream.waiting_count() != 0 => {
                    self.preserve()?;
                    continue;
                }
                ShutdownMode::Clear => {
                    if let Some(id) = self.stream.last_committed() {
                        self.clear(id)?;
                        continue;
                    }
                }
                ShutdownMode::Preserve | ShutdownMode::Detach => {}
            }

            self.stream.surfaces = Vec::new();
            self.stream.ready = VecDeque::new();
            break;
        }

        Ok(self.stream.pending_bytes())
    }

    fn preserve(&mut self) -> Result<(), ShutdownError> {
        let Some(mut presentation) = self
            .stream
            .next_presentation()
            .map_err(ShutdownError::Presentation)?
        else {
            return Ok(());
        };
        let (bytes, commands) = match presentation.encode_bytes() {
            Ok(result) => result,
            Err(error) => {
                let id = presentation.surface();
                presentation.state.waiting = Some(presentation.prepared);
                self.stream.ready.push_front(id);
                return Err(ShutdownError::Encode(error));
            }
        };
        presentation
            .queue_output_with_commands(bytes, commands)
            .map_err(|error| ShutdownError::Encode(EncodeError::Limit(error)))
    }

    fn clear(&mut self, id: SurfaceId) -> Result<(), ShutdownError> {
        let backend = self
            .stream
            .backend()
            .ok_or(ShutdownError::Encode(EncodeError::NoBackend))?;
        if !backend.features().cleanup {
            return Err(ShutdownError::CleanupUnsupported(backend.backend()));
        }

        let surface_error = |error| ShutdownError::Presentation(PresentError::Surface(error));
        let max_output = self.stream.limits.max_output_bytes;
        let available = self.stream.available_bytes();
        let (bytes, commands) = match backend.backend() {
            Backend::Kitty => {
                let number = self
                    .stream
                    .kitty_id(id)
                    .map_err(surface_error)?
                    .ok_or(ShutdownError::CleanupUnsupported(Backend::Kitty))?;
                kitty::clear(number, max_output, available)
            }
            mode => {
                let Some((_, cells)) = self.stream.previous_footprint(id).map_err(surface_error)?
                else {
                    return Ok(());
                };
                if mode == Backend::Sixel {
                    sixel::clear(cells, max_output, available)
                } else {
                    text::clear(cells, max_output, available)
                }
            }
        }
        .map_err(ShutdownError::Encode)?;

        let (state, output, stats) = self.stream.presentation_slots(id).map_err(surface_error)?;
        if let Some(frame) = state.committed.take() {
            stats.encoded(bytes.len(), commands);
            *output = Some(PendingOutput::new(id, state.surface, frame, bytes, None));
        }

        Ok(())
    }

    /// Acknowledge bytes from the last [`Self::pending_bytes`] slice.
    ///
    /// # Errors
    /// Returns [`io::ErrorKind::InvalidInput`] for an excessive count.
    pub fn advance(&mut self, count: usize) -> io::Result<()> {
        self.stream.advance(count)
    }

    /// Finish all shutdown transfers without flushing the writer.
    ///
    /// # Errors
    /// Returns preparation errors from [`Self::pending_bytes`] or
    /// [`ShutdownError::Io`] on a write failure, including [`io::ErrorKind::WouldBlock`].
    /// Resume by calling this method again on the same transport.
    pub fn write_to(
        &mut self,
        writer: &mut (impl io::Write + ?Sized),
    ) -> Result<(), ShutdownError> {
        while !self.pending_bytes()?.is_empty() {
            self.stream.write_to(writer).map_err(ShutdownError::Io)?;
        }

        Ok(())
    }

    /// Update limits to retry a transfer that could not be prepared.
    ///
    /// # Errors
    /// As for [`SurfaceStream::set_limits`].
    pub fn set_limits(&mut self, limits: Limits) -> Result<(), LimitError> {
        self.stream.set_limits(limits)
    }

    /// Cumulative stream counters. Cleanup contributes bytes and commands
    /// without counting as a transmitted frame.
    #[must_use]
    pub fn statistics(&self) -> Statistics {
        self.stream.statistics()
    }

    /// Heap capacity still retained by the stream.
    #[must_use]
    pub fn working_bytes(&self) -> usize {
        self.stream.working_bytes()
    }
}
