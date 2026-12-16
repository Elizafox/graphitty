# Changelog

## Unreleased

- The optional `kitty-compression` feature adds lossless zlib compression
  for Kitty uploads and edits. Enable it with
  `SelectedBackend::with_kitty_compression`. The default remains uncompressed.
  With the feature enabled, exhaustive matches on `EncodeError` must handle
  `EncodeError::Compression`.

## 0.2.0

- `SurfaceStream::half_blocks()` creates a true-colour stream without a
  terminal capability report.
- `SurfaceStream::remove_surface()` removes one image while keeping the
  stream open. Its cells and Kitty ID become available after cleanup.
  Use `SurfaceStream::removal_cells()` to find the text to redraw.
- `SurfaceError` has two new variants, `CleanupRequired` and
  `SurfaceIdsExhausted`. Update exhaustive matches to handle both.
- Fixed incorrect colours in WezTerm by explicitly selecting each SIXEL
  colour register after defining it.
- Added a terminal compatibility matrix and a `diagnose` example for
  checking probe replies, glyph coverage, colour, and image borders.

## 0.1.1

- Minor README update.

## 0.1.0

Initial release of graphitty. Requires Rust 1.95 or later.

- Draw framebuffers with Kitty graphics, SIXEL, half-blocks, quadrants,
  sextants, octants, Braille, or coloured spaces.
- Borrow pixel buffers or use an owned framebuffer. Supported formats are
  RGB888, RGBA8888, BGRA8888, RGB565, indexed colour, and 8-bit greyscale.
- Select a backend explicitly or let graphitty try Kitty, SIXEL, and
  half-blocks in order. Applications can supply their own fallback order.
- Probe for graphics support, cell size, and the default background colour.
  Text and SIXEL can blend transparent pixels over a chosen background.
- Draw, move, and resize multiple images in separate regions of one terminal.
  Surfaces require strict confinement by default.
- Skip unchanged frames and redraw only the affected regions where supported.
- Resume interrupted writes and control which frames to keep when output stalls.
