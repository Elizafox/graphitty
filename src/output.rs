use crate::statistics::UpdateStats;
use crate::{Framebuffer, Surface, SurfaceId, SurfaceStream};
use std::io::{self, ErrorKind, Write};

/// One indivisible transfer. A short write changes only the cursor.
#[derive(Debug)]
pub(crate) struct PendingOutput {
    pub(crate) surface: SurfaceId,
    pub(crate) destination: Surface,
    pub(crate) frame: Framebuffer,
    pub(crate) bytes: Vec<u8>,
    update: Option<UpdateStats>,
    offset: usize,
}

impl PendingOutput {
    pub(crate) const fn new(
        surface: SurfaceId,
        destination: Surface,
        frame: Framebuffer,
        bytes: Vec<u8>,
        update: Option<UpdateStats>,
    ) -> Self {
        Self {
            surface,
            destination,
            frame,
            bytes,
            offset: 0,
            update,
        }
    }

    pub(crate) const fn started(&self) -> bool {
        self.offset != 0
    }

    pub(crate) const fn is_frame(&self) -> bool {
        self.update.is_some()
    }

    fn remaining(&self) -> &[u8] {
        self.bytes.split_at(self.offset).1
    }
}

impl SurfaceStream {
    /// Bytes left to write from the current transfer.
    ///
    /// The slice stays the same until you call [`Self::advance`],
    /// [`Self::write_to`], or cancel an unstarted transfer with
    /// [`Self::remove_surface`]. An empty slice means there are no encoded bytes
    /// left. [`Self::next_presentation`] may still have another frame ready.
    #[must_use]
    pub fn pending_bytes(&self) -> &[u8] {
        self.output.as_ref().map_or(&[], PendingOutput::remaining)
    }

    /// Record how many bytes the writer accepted from [`Self::pending_bytes`].
    ///
    /// Zero leaves the stream unchanged. Accepting the final byte commits
    /// the frame and lets the next surface start writing.
    ///
    /// # Example
    ///
    /// A writer with room for two bytes accepts the first half of a transfer.
    /// [`Self::write_to`] then picks up where the short write stopped.
    ///
    /// ```
    /// use std::io::Write;
    ///
    /// # use graphitty::{CellRect, Confinement, Damage, FrameLayout, FrameView,
    /// #     PixelFormat, Scale, Surface, SurfaceStream};
    /// # let mut stream = SurfaceStream::new(None, Confinement::Strict)?;
    /// # let cells = CellRect { column: 0, row: 0, columns: 4, rows: 1 };
    /// # let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
    /// # let layout = FrameLayout { width: 4, height: 1, stride: 4, format: PixelFormat::Gray8 };
    /// # let frame = FrameView::new(layout, &[1, 2, 3, 4], None)?;
    /// # if let Some(update) = stream.present(id, frame, Damage::Full)? {
    /// #     update.queue_output(vec![1, 2, 3, 4])?;
    /// # }
    /// assert_eq!(stream.pending_bytes(), [1, 2, 3, 4]);
    ///
    /// let mut first = [0; 2];
    /// let written = first.as_mut_slice().write(stream.pending_bytes())?;
    /// stream.advance(written)?;
    ///
    /// assert_eq!(first, [1, 2]);
    /// assert_eq!(stream.statistics().transmitted, 0);
    ///
    /// let mut rest = Vec::new();
    /// stream.write_to(&mut rest)?;
    ///
    /// assert_eq!(rest, [3, 4]);
    /// assert_eq!(stream.statistics().transmitted, 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Returns [`ErrorKind::InvalidInput`] without advancing if `count`
    /// exceeds the pending length.
    pub fn advance(&mut self, count: usize) -> io::Result<()> {
        if count == 0 {
            return Ok(());
        }

        let Some(output) = self
            .output
            .as_mut()
            .filter(|output| count <= output.remaining().len())
        else {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "count exceeds pending output",
            ));
        };

        let next = output.offset.strict_add(count);
        if next < output.bytes.len() {
            output.offset = next;
        } else {
            let surface = output.surface;
            let (state, pending, stats) =
                self.presentation_slots(surface).map_err(io::Error::other)?;
            // A cleanup transfer owns the old frame until the last byte,
            // then releases it without committing a new presentation.
            if let Some(done) = pending.take()
                && let Some(update) = done.update
            {
                stats.complete(update);
                state.surface = done.destination;
                state.committed = Some(done.frame);
            }
        }

        self.stats.bytes_written = self.stats.bytes_written.saturating_add(count as u64);
        Ok(())
    }

    /// Write the current transfer, retrying short writes and interruptions.
    ///
    /// This leaves the writer unflushed. A buffered writer can accept a frame
    /// before it reaches the terminal. Once this call succeeds, use
    /// [`Self::next_presentation`] to take any waiting frame.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::WriteZero`] on zero progress and propagates other
    /// write errors, including [`ErrorKind::WouldBlock`]. The stream keeps
    /// the unwritten bytes. On `WouldBlock`, wait for the writer to become
    /// writable and call `write_to` again. If the connection is lost, discard
    /// the stream with it.
    pub fn write_to(&mut self, writer: &mut (impl Write + ?Sized)) -> io::Result<()> {
        while let Some(output) = &self.output {
            let bytes = output.remaining();
            match writer.write(bytes) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) if n > bytes.len() => {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "writer reported more bytes than offered",
                    ));
                }
                Ok(n) => self.advance(n)?,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        CellRect, Confinement, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface,
        SurfaceStream,
    };

    #[test]
    fn baseline_changes_only_when_the_final_byte_is_accepted() {
        let mut stream = SurfaceStream::new(None, Confinement::Strict).unwrap();
        let cells = CellRect {
            column: 0,
            row: 0,
            columns: 1,
            rows: 1,
        };
        let id = stream
            .add_surface(Surface::new(cells, Scale::Stretch))
            .unwrap();
        let layout = FrameLayout {
            width: 1,
            height: 1,
            stride: 1,
            format: PixelFormat::Gray8,
        };
        let first = FrameView::new(layout, &[10], None).unwrap();
        let next = FrameView::new(layout, &[20], None).unwrap();
        stream
            .present(id, first, Damage::Full)
            .unwrap()
            .unwrap()
            .commit();
        stream
            .present(id, next, Damage::Auto)
            .unwrap()
            .unwrap()
            .queue_output(vec![1, 2, 3])
            .unwrap();

        for expected in [10, 10, 20] {
            stream.advance(1).unwrap();
            let (state, _, _) = stream.presentation_slots(id).unwrap();
            let committed = state.committed.as_ref().unwrap().view();
            assert_eq!(
                committed.pixel(0, 0),
                Some([expected, expected, expected, 255])
            );
        }
    }
}
