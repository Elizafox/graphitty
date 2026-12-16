# SIXEL graphics

SIXEL draws a pixel raster at the cursor. It divides the image into bands
six pixels high and paints each colour in a separate pass. A single SIXEL
character selects the pixels to paint in one column of a band. This works
well for diagrams, sprites, and other images with a small palette.

## Requirements

- Cursor-relative SIXEL graphics with square raster pixels
- Absolute cursor positioning and a cell-aligned image origin
- Current cell dimensions in pixels
- 16 or 256 colour registers, depending on the selected colour depth

**Partial updates** require the terminal to preserve unset bits and keep
register changes from recolouring earlier images.

**Cleanup** requires spaces to erase graphics only in the cells they cover.

A SIXEL advertisement in `ProbeReport` gives no information about scrolling,
register isolation, or erasure.

## Getting started

This program encodes a two-colour checkerboard for a terminal with 6×13
pixel cells. The four columns and two rows give a 24×26 pixel raster.
Replace the cell size with your terminal's measurements before displaying
it. The example assumes an empty screen and leaves partial updates and
cleanup disabled.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellMetrics, CellRect, ColourDepth,
    Confinement, Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport,
    Requirement, Scale, Surface, SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        cell_metrics: Some(CellMetrics { width: 6, height: 13 }),
        sixel: Some(BackendCapabilities {
            colour_depth: ColourDepth::Colours16,
            placement: PlacementSupport::Cells,
            partial_updates: false,
            cleanup: false,
            confinement: Confinement::BestEffort,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Sixel, &[Requirement::CellMetrics])?;
    let mut stream = SurfaceStream::with_backend(backend)?;
    let cells = CellRect { column: 1, row: 1, columns: 4, rows: 2 };
    let mut surface = Surface::new(cells, Scale::Stretch);

    surface.confinement = Confinement::BestEffort;

    let id = stream.add_surface(surface)?;

    let palette = [[56, 34, 108, 255], [255, 196, 64, 255]];
    let layout = FrameLayout { width: 2, height: 2, stride: 2, format: PixelFormat::Indexed8 };
    let frame = FrameView::new(layout, &[0, 1, 1, 0], Some(&palette))?;
    let mut output = Vec::new();
    if let Some(update) = stream.present(id, frame, Damage::Auto)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert_eq!(stream.statistics().transmitted, 1);

    Ok(())
}
```

`Surface::new` requires strict confinement by default. The example explicitly
accepts `BestEffort` on the surface because the application has yet to check
whether drawing can affect nearby cells.

## Placement and scaling

The encoder needs `CellMetrics` even for `Scale::Stretch`. It uses the cell
size to convert screen positions into pixels and samples the source with
nearest-neighbour interpolation. If the font size changes, finish outstanding
output and create a stream with the new metrics.

The raster must start on a cell boundary. A centred image may start between
cells, even with zero offset. For `Native`, `Integer`, or `Fit` scaling, use
`Alignment::Start` on both axes with zero offset to keep the origin aligned.
The right and bottom edges may fall inside a cell.

## Colour and transparency

A register holds one RGB colour. `ColourDepth::Colours16` allows 16 registers.
Both `Colours256` and `TrueColour` allow up to 256. graphitty blends pixels
over `Surface::background` (black by default) and rounds each transmitted RGB
channel to a whole percentage.

- An indexed palette that fits keeps its register numbers.
- Otherwise, graphitty sorts the distinct colours in the source after
  compositing. If they fit, each gets its own register.
- If there are too many colours, graphitty maps them to a conventional
  16-colour ANSI palette or the 256-colour palette's RGB cube and grey ramp.

graphitty explicitly selects each register after defining it. Without
this step, WezTerm can paint the first band with the previous colour.
The selection adds two to four bytes per colour per raster.

graphitty asks the terminal to preserve unset bits in each pass (`P2=1`).
This protects other colour planes and pixels below the final short band.
Transparent source pixels still paint the composited colour.

## Partial updates

A patch starts at a cell boundary. graphitty scales the source damage,
rounds out to the enclosing cells, and clips at the image edges. Each
rectangle starts its own six-row bands and defines the colours it uses.
For a 6×13 cell, a one-cell update has two full bands and one row in a
third band.

Switching between exact and reduced colour mapping can change pixels
outside the patch, so graphitty repaints the full image. It also chooses a
full repaint when that costs no more bytes than the patches.

## Confinement

Choose cells inside the scrolling margins. graphitty checks reservations
and cell alignment. The application sets terminal modes and restores the
cursor. Keep the geometry and modes fixed until the last byte of the
transfer has been written.

**Leave the last row of the scrolling region free.** On Xwayland, both
xterm and Konsole scrolled when a one-cell raster filled the bottom-right
cell. Drawing against the right edge one row higher preserved the text at
the top of the screen in both terminals.

Before reporting `Confinement::Strict`, check that the terminal draws at the
cursor, preserves adjacent cells, and isolates colour registers. A shared
register can change the appearance of a distant graphic even when every
pixel in the new raster falls inside its reservation.

### Leaving room in Konsole

Konsole 23.08.5, 26.08.3, and 26.12.0 erased the text column immediately
to the right of each raster ([KDE bug 530450]). Use
`Confinement::BestEffort` and leave one full column empty on that side,
including after a move or resize.

- With `Scale::Stretch`, leave the column outside the surface. Stretching
  fills the entire reservation.
- With `Scale::Native`, you can include the spare column in the reservation.
  For a 24×36 pixel image in 8×18 pixel cells, reserve four columns and
  two rows. Set both alignments to `Alignment::Start` so the image occupies
  the first three columns.

If the adjacent text is a border you control, you can instead redraw it
after each completed transfer. This restored the border on all three builds.
The terminal can still erase the border while drawing.

## Moving and clearing

Enable `cleanup` only where writing spaces removes covered graphics locally.
Use normal text replacement with delayed or disabled wrap and reserve whole
cells free of unrelated content, including wide characters crossing an edge.

After `reconfigure_surface`, finish the current transfer and send the redraw
from `next_presentation`. With cleanup enabled, moves and resizes blank the
entire previous image area before drawing the replacement. Shrinking an
image can expose pixels inside a cell the new image still occupies.
For removal, save `stream.removal_cells(id)?`, call `stream.remove_surface(id)?`,
and send the blanking commands with `write_to`. Redraw text in the saved
rectangle, including partially covered cells. `ShutdownMode::Clear` blanks
all remaining images. Blanking resets text attributes and cannot recover
prior text or restore shared registers.

With cleanup disabled, save the regions from `Presentation::vacated_cells`
before encoding and erase the old graphics yourself. Those regions cover
only cells that become completely free. Clear the old image before redrawing
if the terminal cannot replace it exactly.

## Performance

SIXEL compresses repeated columns within a colour plane. Flat fills take
few bytes. A band with many scattered colours needs more passes and longer
commands. For indexed artwork, keeping the palette within the register
budget avoids a search for distinct colours across the source frame.
Many small patches can also be costly because each carries its own colour
definitions.

## Terminal compatibility

### Tested configurations

See the [terminal compatibility matrix][compatibility] for the cell sizes,
terminal modes, and results for each configuration.

- **xterm 411** kept drawing inside the reservation with a spare row,
  cursor-relative drawing (mode 80 reset), private registers (1070 set),
  and 8452 reset. With shared registers, avoid sharing the screen and
  disable partial updates.
- **Konsole 26.08.3 and 26.12.0** removed full and patched images with
  spaces. Erase character (ECH) also removed a neighbouring graphic
  ([KDE bug 530448]).
- **Konsole 23.08.5** left images visible after both spaces and ECH.
  Disable `cleanup` and prefer Kitty graphics for images that move.
- **WezTerm** passed the placement, movement, and cleanup checks with
  mode 1070 set or reset. A one-cell draw at the bottom right of a fresh
  80×24 grid did not scroll.

[compatibility]: compatibility.md
[KDE bug 530448]: https://bugs.kde.org/show_bug.cgi?id=530448
[KDE bug 530450]: https://bugs.kde.org/show_bug.cgi?id=530450

If cursor position matters, query it after drawing. After a two-row raster
at row 4, column 5, xterm reported row 5, column 5 and Konsole reported
row 6, column 1. These cursor reports use one-based coordinates.

### Checking another terminal

Microsoft [introduced SIXEL in Windows Terminal 1.22](https://devblogs.microsoft.com/commandline/windows-terminal-preview-1-23-release/).
To check a terminal, surround two adjacent surfaces with coloured text
and a separate graphic. Check the first six rows of a solid fill against
the rest of the image. Reuse a register for different colours, force a
refresh, patch one cell, move across the old image, and then clear.
Check the surrounding pixels after each step.

## References

- [XTerm SIXEL controls and mode definitions](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-Sixel-Graphics)
