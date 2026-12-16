// Markdown uses the first definition of each link. Point at rustdoc pages
// here and at sibling Markdown files when reading the guides in the repository.
//! [compatibility]: crate::guides::compatibility
//! [half-blocks]: crate::guides::half_blocks
//! [quadrants]: crate::guides::quadrants
//! [sextants]: crate::guides::sextants
//! [octants]: crate::guides::octants
//! [braille]: crate::guides::braille
//! [coloured-spaces]: crate::guides::coloured_spaces
//! [text]: crate::guides::text
//! [kitty]: crate::guides::kitty
//! [sixel]: crate::guides::sixel
//!
#![doc = include_str!("../docs/README.md")]
//!
//! ## API reference
//!
//! - [Probing a terminal](crate::Probe#example)
//! - [Selecting one backend](crate::Capabilities#example)
//! - [Automatic selection](crate::Capabilities::select_auto)
//! - [Custom preference order](crate::Capabilities::select_preferred)
//! - [Finishing a stream](crate::SurfaceStream::shutdown)

/// [kitty]: crate::guides::kitty
/// [sixel]: crate::guides::sixel
/// [text]: crate::guides::text
/// [half-blocks]: crate::guides::half_blocks
/// [coloured-spaces]: crate::guides::coloured_spaces
/// [quadrants]: crate::guides::quadrants
/// [sextants]: crate::guides::sextants
/// [octants]: crate::guides::octants
/// [braille]: crate::guides::braille
/// [tests]: https://github.com/Elizafox/graphitty/blob/main/tests/terminal/README.md
///
#[doc = include_str!("../docs/compatibility.md")]
pub mod compatibility {}

/// [compatibility]: crate::guides::compatibility
/// [half-blocks]: crate::guides::half_blocks
/// [quadrants]: crate::guides::quadrants
/// [sextants]: crate::guides::sextants
/// [octants]: crate::guides::octants
/// [braille]: crate::guides::braille
/// [coloured-spaces]: crate::guides::coloured_spaces
///
#[doc = include_str!("../docs/text.md")]
/// - [Samples per cell](crate::Backend::samples_per_cell)
/// - [Setting the surface background](crate::Surface::background)
/// - [Repainting a region](crate::SurfaceStream::invalidate_region)
/// - [Restoring exposed text](crate::Presentation::vacated_cells)
pub mod text {}

// rustdoc leaves relative image paths untouched. Embed the PNGs so the
// guides also work offline. Regenerate rustdoc.inc from docs/images with
// for img in *.png; do
//     printf '[%s-image]: data:image/png;base64,%s\n' "${img%.png}" "$(base64 -w0 "$img")"
// done > rustdoc.inc
#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/half-blocks.md")]
/// - [Setting the surface background](crate::Surface::background)
/// - [Repainting a region](crate::SurfaceStream::invalidate_region)
pub mod half_blocks {}

#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/quadrants.md")]
/// - [Quadrant capabilities](crate::Capabilities::quadrants)
pub mod quadrants {}

#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/sextants.md")]
/// - [Sextant capabilities](crate::Capabilities::sextants)
/// - [Fitting an image to a surface](crate::Scale::Fit)
pub mod sextants {}

#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/octants.md")]
/// - [Octant capabilities](crate::Capabilities::octants)
/// - [Automatic damage tracking](crate::Damage::Auto)
pub mod octants {}

#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/braille.md")]
/// - [Braille capabilities](crate::Capabilities::braille)
/// - [Setting the surface background](crate::Surface::background)
pub mod braille {}

#[doc = include_str!("../docs/images/rustdoc.inc")]
/// [text]: crate::guides::text
/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/coloured-spaces.md")]
/// - [Coloured space capabilities](crate::Capabilities::coloured_spaces)
/// - [Choosing a fallback order](crate::Capabilities::select_preferred)
pub mod coloured_spaces {}

/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/kitty.md")]
/// - [Reserving image IDs](crate::SurfaceStream::with_kitty_ids)
/// - [Moving a surface](crate::SurfaceStream::reconfigure_surface)
pub mod kitty {}

/// [compatibility]: crate::guides::compatibility
///
#[doc = include_str!("../docs/sixel.md")]
/// - [Placing a native-size SIXEL image](crate::Surface#example)
/// - [Restoring exposed text](crate::Presentation::vacated_cells)
pub mod sixel {}
