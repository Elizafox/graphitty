# Drawing with text

Each text backend writes one character per cell. The character determines
which parts of the cell take the foreground colour. The background colour
fills the rest. Pick a guide to see the same image at each resolution.
The [terminal compatibility matrix][compatibility] lists the fonts and
cell sizes used for the screenshots.

| Backend                            | Samples per cell | Samples in 80×36 cells | When to use it                                     |
| ---------------------------------- | ---------------- | ---------------------- | -------------------------------------------------- |
| [Coloured spaces][coloured-spaces] | 1×1              | 80×36                  | ANSI terminals without reliable Unicode support    |
| [Half-blocks][half-blocks]         | 1×2              | 80×72                  | General use, especially gradients                  |
| [Quadrants][quadrants]             | 2×2              | 160×72                 | Small sprites and diagonal edges                   |
| [Sextants][sextants]               | 2×3              | 160×108                | More vertical detail where octants are unavailable |
| [Octants][octants]                 | 2×4              | 160×144                | Detailed pixel art with few colours per cell       |
| [Braille][braille]                 | 2×4              | 160×144                | Monochrome line drawings and graphs                |

[compatibility]: compatibility.md
[coloured-spaces]: coloured-spaces.md
[half-blocks]: half-blocks.md
[quadrants]: quadrants.md
[sextants]: sextants.md
[octants]: octants.md
[braille]: braille.md

## Requirements

- Absolute cursor positioning and a cell-aligned image origin
- Text replacement mode with delayed or disabled line wrap
- ANSI background colours at the selected depth

**Unicode modes** also require UTF-8, foreground colours, and single-column
glyphs for the chosen set. Coloured spaces use only ASCII and control
sequences.

**Scaling** with `Native`, `Fit`, or `Integer` requires the current cell
size in pixels. `Stretch` works without it.

**Cleanup** requires the erase-character command (ECH).

## Selecting a text backend

Report each usable backend separately. `Probe` cannot check font coverage
or glyph width. Even in a UTF-8 terminal, the choice of font matters.
Half-blocks are widely available, so `HalfBlocks` is the only text backend
that `select_auto` tries. Use `select` to request one backend or
`select_preferred` to supply your own fallback order.

This application prefers octants. It knows that the current font can
display quadrants and has no information about octants, so graphitty
chooses quadrants.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, ColourDepth, Confinement,
    PlacementSupport, Requirement,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let text = BackendCapabilities {
        colour_depth: ColourDepth::Colours256,
        placement: PlacementSupport::Cells,
        partial_updates: true,
        cleanup: false,
        confinement: Confinement::Strict,
    };
    let terminal = Capabilities {
        quadrants: Some(text),
        coloured_spaces: Some(text),
        ..Capabilities::default()
    };
    let order = [Backend::Octants, Backend::Quadrants, Backend::ColouredSpaces];
    let selected = terminal.select_preferred(&order, &[Requirement::StrictConfinement])?;

    assert_eq!(selected.backend(), Backend::Quadrants);
    Ok(())
}
```

## Placement and scaling

Call `samples_per_cell()` on the selected `Backend` to get the number of
samples across and down each cell. With `Scale::Stretch`, multiply those
numbers by the surface's columns and rows to get the sampling resolution.
Other source sizes use nearest-neighbour sampling.

With cell metrics, graphitty first calculates the image size in pixels,
then rounds each dimension up to a whole number of samples. Unused
samples at the right or bottom edge take `Surface::background`.

Centring can put the origin between cells. If placement returns
`SurfaceError::UnsupportedPlacement`, set `surface.horizontal` and
`surface.vertical` to `Alignment::Start` and leave the pixel offset at zero.

## Colour and transparency

Transparent pixels blend over `Surface::background`, initially black.
To match the terminal theme, use the default colour returned by an
optional OSC 11 query or supply the colour of the surrounding panel.
Drawing replaces any text in the cell.

Coloured spaces need one colour per cell. Half-blocks have a separate
colour for each sample. For denser grids, graphitty can reproduce a
two-colour pattern directly. If there are more colours, it tries each
way of splitting the samples into two groups and chooses the pair of
averages with the least squared RGB error. It then converts the colours
to the selected depth.

| `ColourDepth` | How colours are chosen                                                                                                  |
| ------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `TrueColour`  | Send the red, green, and blue channels directly.                                                                        |
| `Colours256`  | Find the closest colour across the 6×6×6 RGB cube and the 24 shades of grey. Skip the theme-dependent first 16 entries. |
| `Colours16`   | Match against conventional normal and bright ANSI colours. The terminal theme decides how those indices look.           |

## Partial updates

Changing one sample can change the entire cell. A partial update recomputes
that cell from the retained frame, including samples outside the damaged
rectangle. `Damage::Auto` can skip output when downsampling hides a change
or the resulting glyph and colours stay the same.

If something writes over the image, call `invalidate_region` with a
rectangle in source pixels or `invalidate_surface`, then present again.

## Confinement

Reserve whole cells. Keep wide characters from crossing the boundary,
and check that every glyph advances exactly one column. A missing glyph
may appear as a box even when the cursor advances correctly.

graphitty positions each text run, resets text attributes, and cancels
pending wrap at the right edge of the image. A terminal that wraps
immediately may already have scrolled by then. Check the last column
and the bottom scrolling margin before reporting strict confinement.
Restore your text style and cursor position before continuing with
ordinary text.

## Moving and clearing

Call `reconfigure_surface` to move the image or change its background.
Finish the current transfer, then encode and write the redraw from
`next_presentation`. A background change repaints the image from the
retained source pixels.

With `cleanup` enabled, graphitty uses ECH to erase cells the image leaves
behind. Erasure uses the terminal's default background. For a move, save
`Presentation::vacated_cells()` before encoding. For removal, save
`stream.removal_cells(id)?` before calling `stream.remove_surface(id)?`.
Redraw the underlying text in those cells after `write_to` finishes.
`ShutdownMode::Clear` erases all remaining images. With cleanup disabled,
erase vacated cells yourself after a move. Removing a visible surface
returns `SurfaceError::CleanupRequired` in that case.

## Performance

Long runs of the same colours need few attribute changes. Noise can
require a colour change for every cell. With partial updates enabled,
graphitty chooses the smaller of a partial and full redraw, preferring
fewer commands when the byte counts tie. For animation, start with
`Damage::Auto` and compare `statistics().bytes_written` across frames.

## References

- [XTerm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
