//! Draw a framebuffer in a terminal using coloured text, Kitty graphics, or SIXEL.
//!
//! graphitty turns pixels into terminal commands. The library consumer writes
//! the bytes and controls input, terminal modes, and the cursor.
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
//! To fit two pixels into one cell, the half-block backend writes a red
//! `▀` on a blue background. This example targets the top-left cell of a
//! UTF-8 truecolour terminal and collects the output in a vector.
//!
//! ```
//! use graphitty::{
//!     Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
//!     Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Scale, Surface,
//!     SurfaceStream,
//! };
//!
//! let terminal = Capabilities {
//!     half_blocks: Some(BackendCapabilities {
//!         colour_depth: ColourDepth::TrueColour,
//!         placement: PlacementSupport::Cells,
//!         partial_updates: true,
//!         cleanup: true,
//!         confinement: Confinement::Strict,
//!     }),
//!     ..Capabilities::default()
//! };
//! let backend = terminal.select(Backend::HalfBlocks, &[])?;
//! let mut stream = SurfaceStream::with_backend(backend)?;
//! let cell = CellRect { column: 0, row: 0, columns: 1, rows: 1 };
//! let id = stream.add_surface(Surface::new(cell, Scale::Stretch))?;
//!
//! let layout = FrameLayout { width: 1, height: 2, stride: 3, format: PixelFormat::Rgb888 };
//! let pixels = [255, 0, 0, 0, 0, 255];
//! let frame = FrameView::new(layout, &pixels, None)?;
//! let mut output = Vec::new();
//! if let Some(update) = stream.present(id, frame, Damage::Auto)? {
//!     update.encode()?;
//!     stream.write_to(&mut output)?;
//! }
//!
//! assert!(!output.is_empty());
//! assert!(stream.present(id, frame, Damage::Auto)?.is_none());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! To draw on screen, pass a locked [`stdout`](std::io::stdout) to
//! [`write_to`](SurfaceStream::write_to) and flush it after the frame.
//! Run `cargo run --example blocking` to see a gradient in an empty terminal
//! at least 36 columns by 12 rows.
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
//! Use [`SurfaceStream::shutdown`] to finish outstanding writes and optionally
//! remove the graphics. Dropping a stream sends nothing.
//!
//! # Choosing a backend
//!
//! [Compare the backends](guides) before setting up [`Capabilities`].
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
//!   image without sending the pixels again.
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
pub use limits::{LimitError, Limits};
pub use presentation::{Damage, PixelRect, PresentError, Presentation};
pub use probe::{Probe, ProbeReport, Support};
pub use shutdown::{Shutdown, ShutdownError, ShutdownMode};
pub use statistics::Statistics;
pub use surface::{
    Alignment, CellMetrics, CellRect, Confinement, PixelOffset, Placement, Scale, Surface,
    SurfaceError, SurfaceId, SurfaceStream,
};
