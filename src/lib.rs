//! Draw a framebuffer in a terminal using coloured text, Kitty graphics, or SIXEL.
//!
//! graphitty turns pixels into terminal commands. The consumer supplies
//! the writer and controls input, terminal modes, and the cursor.
//!
//! # Core concepts
//!
//! - A [`Backend`] draws images using coloured text or a graphics protocol.
//!   [`Capabilities`] lists the backends and features your terminal supports.
//! - Use one [`SurfaceStream`] per terminal connection. It remembers the
//!   last frame for each surface and writes one update at a time.
//! - A [`Surface`] reserves a rectangle of terminal cells for an image. Each
//!   cell is one character position. [`Scale`] and [`Alignment`] control how
//!   the image fits inside the rectangle.
//! - [`Confinement`] describes whether drawing can affect neighbouring cells.
//!   Surfaces default to [`Strict`](Confinement::Strict), so registration fails
//!   if the backend cannot guarantee those cells stay untouched. Set
//!   [`Surface::confinement`] to [`BestEffort`](Confinement::BestEffort) to
//!   accept that risk.
//! - A [`Framebuffer`] owns the pixels and optional palette for one image.
//!   Call [`Framebuffer::view`] to borrow them, or use [`FrameView::new`] to
//!   borrow your own buffer. [`FrameLayout`] gives the image dimensions,
//!   pixel format, and row stride in bytes.
//! - [`Damage`] tells graphitty which source pixels changed. [`Damage::Auto`]
//!   compares frames for you and skips unchanged images.
//!
//! # Draw a frame
//!
//! This example draws a 2×2 red and blue checkerboard in the top-left two
//! cells of a UTF-8 terminal. [`SurfaceStream::half_blocks`] assumes true
//! colour and single-column block characters. Each cell holds two pixels,
//! one above the other.
//!
//! ```rust
//! use graphitty::{
//!     CellRect, Damage, FrameLayout, FrameView, PixelFormat, Scale, Surface, SurfaceStream,
//! };
//! use std::io::{self, Write};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut stream = SurfaceStream::half_blocks()?;
//!     let cells = CellRect { column: 0, row: 0, columns: 2, rows: 1 };
//!     let id = stream.add_surface(Surface::new(cells, Scale::Stretch))?;
//!
//!     let red = [255, 0, 0];
//!     let blue = [0, 0, 255];
//!     let pixels = [red, blue, blue, red];
//!     let layout = FrameLayout { width: 2, height: 2, stride: 6, format: PixelFormat::Rgb888 };
//!     let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
//!
//!     let mut output = io::stdout().lock();
//!     if let Some(update) = stream.present(id, frame, Damage::Auto)? {
//!         update.encode()?;
//!         stream.write_to(&mut output)?;
//!         writeln!(output)?; // Leave the next line for the shell prompt.
//!         output.flush()?;
//!     }
//!
//! #     assert!(stream.statistics().bytes_written > 0);
//! #     assert!(stream.present(id, frame, Damage::Auto)?.is_none());
//! #     assert!(stream.pending_bytes().is_empty());
//!     Ok(())
//! }
//! ```
//!
//! Each row contains two RGB pixels, so the [stride](FrameLayout::stride)
//! is six bytes. To enlarge the checkerboard, change `columns` to 12 and
//! `rows` to 3. [`Scale::Stretch`] fits the same pixels to the larger surface.
//!
//! Run `cargo run --example blocking` to see a gradient in an empty terminal
//! at least 36 columns wide and 12 rows high.
//!
//! # Updating the display
//!
//! Register each surface with [`SurfaceStream::add_surface`]. Cell coordinates
//! start at zero in the top left. Without [`CellMetrics`], use [`Scale::Stretch`].
//!
//! Pass the surface ID and a [`FrameView`] to [`SurfaceStream::present`].
//! You can reuse the pixel buffer as soon as it returns. If it returns a
//! [`Presentation`], call [`encode`](Presentation::encode) to queue the terminal
//! commands, then [`write_to`](SurfaceStream::write_to) to send them.
//! If something else overwrites the display, call
//! [`SurfaceStream::invalidate_surface`] to force a repaint.
//!
//! If the writer stalls, [`SurfaceStream::submit`] lets you replace waiting
//! frames while the current transfer finishes. Run
//! `cargo run --example nonblocking` to see two surfaces share a bounded channel.
//!
//! To remove one image, call [`SurfaceStream::remove_surface`] and send the
//! cleanup commands with [`SurfaceStream::write_to`]. Save the
//! [occupied cells](SurfaceStream::removal_cells) first if you need to redraw
//! text underneath. Use [`SurfaceStream::shutdown`] to finish the whole stream.
//! Dropping a stream results in outstanding changes being dropped as well.
//!
//! # Choosing a backend
//!
//! [Compare the backends](guides) and check the
//! [terminal compatibility matrix](guides::compatibility) before setting up
//! [`Capabilities`].
//! Use [`Capabilities::select_auto`] to try Kitty, SIXEL, and half-blocks in
//! order. Use [`Capabilities::select_preferred`] for a custom order or
//! [`Capabilities::select`] to request one backend.
//!
//! An optional [`Probe`] can check for Kitty uploads, SIXEL support, and cell
//! size. To match [`Surface::background`] to the terminal's default colour,
//! enable [`Probe::with_background_query`] and use [`ProbeReport::background`]
//! if the terminal replies.
//!
//! * [Compare text backends](guides::text) or start with
//!   [half-blocks](guides::half_blocks). For finer detail, try
//!   [quadrants](guides::quadrants), [sextants](guides::sextants), or
//!   [octants](guides::octants). [Braille](guides::braille) works well for
//!   monochrome line art. [Coloured spaces](guides::coloured_spaces) use
//!   only ASCII and ANSI control sequences.
//! * [Kitty graphics](guides::kitty) preserves alpha and can move an uploaded
//!   image without sending the pixels again. The optional `kitty-compression`
//!   feature adds [lossless compression](guides::kitty#compression) for
//!   uploads and edits.
//! * [SIXEL](guides::sixel) needs the current cell size in pixels. Check the
//!   [terminal settings](guides::sixel#confinement) before enabling partial
//!   updates or cleanup.

#[cfg(doc)]
pub mod guides;

mod backpressure;
mod bounded_text;
mod capabilities;
mod damage;
mod encode;
mod frame;
mod invalidation;
mod kitty;
mod limits;
mod output;
mod presentation;
mod probe;
mod quantize;
mod reconfigure;
mod sampling;
mod shutdown;
mod sixel;
mod statistics;
mod surface;
mod text;

pub use backpressure::{Backpressure, SubmitOutcome};
pub use capabilities::{
    Backend, BackendCapabilities, Capabilities, CapabilityError, ColourDepth, PlacementSupport,
    Requirement, SelectedBackend, SelectionError,
};
pub use encode::EncodeError;
pub use frame::{FrameError, FrameLayout, FrameView, Framebuffer, PixelFormat};
#[cfg(feature = "kitty-compression")]
pub use kitty::Compression;
pub use limits::{LimitError, Limits};
pub use presentation::{Damage, PixelRect, PresentError, Presentation};
pub use probe::{Probe, ProbeReport, Support};
pub use shutdown::{Shutdown, ShutdownError, ShutdownMode};
pub use statistics::Statistics;
pub use surface::{
    Alignment, CellMetrics, CellRect, Confinement, PixelOffset, Placement, Scale, Surface,
    SurfaceError, SurfaceId, SurfaceStream,
};
