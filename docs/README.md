# Choosing a rendering backend

Start with [half-blocks] for coloured text. Try [quadrants], [sextants],
or [octants] for finer detail, [Braille] for monochrome line art, and
[coloured spaces][coloured-spaces] for terminals without Unicode.
Choose Kitty for transparency or for images that move often. SIXEL gives
you pixel resolution on terminals that support palette graphics.

| | [Text backends][text] | [Kitty graphics][kitty] | [SIXEL][sixel] |
| --- | --- | --- | --- |
| Terminal requirements | Single-column glyphs and ANSI colours | Direct uploads, placement IDs, and cursor control | Cursor-relative SIXEL and square raster pixels |
| Resolution | From 1×1 to 2×4 samples per cell | Pixels | Pixels |
| Origin | Cell boundary | Cell boundary or pixel offset | Cell boundary |
| Cell size in pixels | Optional for stretch | Optional for stretch | Required |
| Colour | 16, 256, or true colour | RGB or RGBA | 16 or 256 registers |
| Alpha | Blend over `Surface::background` | Preserve straight alpha | Blend over `Surface::background` |
| Partial updates | Rewrite whole cells | Replace rectangles in the stored image | Redraw cell-aligned rectangles clipped to the image |
| Cleanup | Erase characters (ECH) | Delete the owned placement and request release of the image | Write spaces over the old image cells |
| Check for confinement | Glyph width and wrapping | Exclusive image IDs and placement bounds | Scrolling margins, register isolation, and local erasure |

[half-blocks]: half-blocks.md
[quadrants]: quadrants.md
[sextants]: sextants.md
[octants]: octants.md
[braille]: braille.md
[coloured-spaces]: coloured-spaces.md
[text]: text.md
[kitty]: kitty.md
[sixel]: sixel.md

## What a probe can tell you

A `Probe` checks whether the terminal accepts a direct Kitty RGB upload,
advertises SIXEL in its primary device attributes, or reports its cell size.
A missing reply leaves that information unknown. graphitty has no query for
glyph width or text colour depth.

Choose an unused Kitty image ID for `Probe::new`. Write `queries()` between
complete transfers, pass incoming bytes through `feed`, and call `finish` when
the replies arrive or your deadline expires. Keep the other input these
methods return. Typed text can resemble a reply, so treat the results as hints.

For text or SIXEL, `Probe::with_background_query` also requests the
terminal's default background with OSC 11. If `ProbeReport::background` is
`Some(rgb)`, you can set `surface.background = rgb` before registration.
A cell with its own text background may have a different colour.

## Selecting a backend

Fill in `Capabilities` for the protocols your application can use. Leave an
unavailable backend as `None`. Enable `partial_updates` and `cleanup` independently,
after checking the conditions in the corresponding guide. Selection uses
this information without sending any queries.

- `select_auto(&requirements)` tries Kitty, SIXEL, and half-blocks in order.
- `select_preferred(&order, &requirements)` tries only the backends you list,
  in the order you give them.
- `select(backend, &requirements)` checks just that backend. Include
  `Requirement::CellMetrics` to catch a missing cell size when requesting SIXEL.

Set a separate capability report for each text backend you can use.
For example, set `octants` and `half_blocks` and pass
`&[Backend::Octants, Backend::HalfBlocks]` to `select_preferred` to try
octants first.

Both automatic selectors skip SIXEL if the cell size is unknown. If none
of the candidates qualify, `SelectionError::NoMatch` gives the first reason
each failed. Run `cargo run --example auto` to see how the choice changes
with the terminal replies and the application's requirements.

Include `Requirement::Cleanup` if you must erase images on exit and
`Requirement::StrictConfinement` if you use the default surface settings.
Create one `SurfaceStream` with the selected backend. It keeps that backend
for its lifetime, even if a frame fails to encode.

Reserve a non-overlapping `CellRect` for each surface, counting columns and
rows from zero at the top left. graphitty checks these rectangles against
one another. Your application checks the screen edges and scrolling margins.

`BackendCapabilities::confinement` describes what the terminal can guarantee.
`Surface::confinement` describes what your application requires. A new surface
requires `Confinement::Strict`. If the terminal only offers `BestEffort`,
`add_surface` returns `SurfaceError::CannotConfine` unless you explicitly
accept `BestEffort` on the surface. Use that setting only where drawing
outside the reservation is acceptable.

## Running the examples

Each backend guide includes a complete program that collects terminal
commands in a `Vec<u8>`. To display a frame, use a locked `std::io::stdout()`
as the writer in an empty terminal with the stated settings. Import
`std::io::Write` and call `flush()` after `write_to`. Some examples also
move or clear the image, so pause between those steps if you want to
inspect them.

To reproduce a screenshot, run the `text` example from the repository
in a truecolour terminal at least 36 columns wide and 12 rows high.
Each screenshot shows the same 64×32 image in 32×8 cells in Kitty.

Keep other output off the connection until a transfer finishes. On
`WouldBlock`, wait for the writer to become writable and call `write_to`
again. The stream retains the unwritten bytes. Restore the cursor and any
terminal modes your application changed once drawing is complete.

## Finishing a stream

Call `stream.shutdown(mode)` and send the returned `Shutdown` to the same
writer with `write_to`. All modes finish a transfer that has already started.

- `Preserve` also sends waiting frames and leaves the images visible.
- `Clear` discards unstarted frames and removes visible images. This needs
  cleanup support.
- `Detach` discards unstarted frames and leaves the display as it stands.

Dropping the stream or the shutdown handle sends nothing. Flush buffered
output before handing the terminal back.
