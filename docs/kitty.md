# Kitty graphics

Kitty stores an image in the terminal and displays it through a placement.
The image holds the pixels. The placement tells the terminal where to draw
them and how large they should appear. Moving a sprite can take just a
cursor command and a new placement.

## Requirements

- Direct RGB or RGBA uploads, depending on the source format
- An unused, nonzero image ID for each surface
- Support for placement IDs
- Absolute cursor positioning and the `C=1` cursor policy

**Pixel offsets** require the current cell dimensions and support for
placing an image inside a cell.

**Partial updates** require root frame edits with pixel replacement.

**Cleanup** requires targeted deletion by image and placement ID.

The Kitty query in `Probe` tests only a direct RGB upload.

## Getting started

In this example, we reserve image ID 42 for a small blue square. This program
records the commands to draw it, move it four columns to the right, and remove
it. The example assumes that targeted deletion works and leaves frame editing
disabled.

```rust
use graphitty::{
    Backend, BackendCapabilities, Capabilities, CellRect, ColourDepth, Confinement,
    Damage, FrameLayout, FrameView, PixelFormat, PlacementSupport, Requirement,
    Scale, ShutdownMode, Surface, SurfaceStream,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let terminal = Capabilities {
        kitty: Some(BackendCapabilities {
            colour_depth: ColourDepth::TrueColour,
            placement: PlacementSupport::Cells,
            partial_updates: false,
            cleanup: true,
            confinement: Confinement::Strict,
        }),
        ..Capabilities::default()
    };
    let backend = terminal.select(Backend::Kitty, &[Requirement::Cleanup])?;
    let mut stream = SurfaceStream::with_kitty_ids(backend, 42..=42)?;
    let cells = CellRect { column: 1, row: 1, columns: 4, rows: 2 };
    let mut surface = Surface::new(cells, Scale::Stretch);
    let id = stream.add_surface(surface)?;

    let pixels = [[32, 112, 255]; 32 * 32];
    let layout = FrameLayout { width: 32, height: 32, stride: 96, format: PixelFormat::Rgb888 };
    let frame = FrameView::new(layout, pixels.as_flattened(), None)?;
    let mut output = Vec::new();

    if let Some(update) = stream.present(id, frame, Damage::Full)? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    surface.cells.column += 4;
    stream.reconfigure_surface(id, surface)?;

    while let Some(update) = stream.next_presentation()? {
        update.encode()?;
        stream.write_to(&mut output)?;
    }

    assert_eq!(stream.kitty_id(id)?, Some(42));
    assert_eq!(stream.surface(id)?.cells.column, 5);

    stream.shutdown(ShutdownMode::Clear).write_to(&mut output)?;

    Ok(())
}
```

Run `cargo run --example kitty` in an empty Kitty window of at least
36×12 cells with ID 42 free to watch a checkerboard move across the screen.

## Placement and scaling

graphitty moves the cursor to the first cell of the placement. The `C=1`
policy keeps it there while the terminal displays the image.

- Without cell metrics, use `Scale::Stretch`. graphitty uploads the source
  at its original size and requests the specified number of columns and rows.
- With cell metrics, an image at native size can end partway through a cell.
  graphitty omits the row and column counts so the terminal keeps the pixel
  dimensions.
- For a scaled image whose right and bottom edges fall on cell boundaries,
  the terminal scales the original upload. Exact stretch depends on the
  terminal filling the requested rectangle. For other scaled sizes, graphitty
  uses nearest-neighbour sampling to produce an upload of the exact target size.

For an origin inside a cell, report `PlacementSupport::PixelOffsets` and
select with `Requirement::PixelOffsets`. This also checks for cell metrics.
Set `surface.offset` to a `PixelOffset` smaller than one cell on each axis.
The inset leaves the far edges fixed. Centring a smaller image can also
produce an origin inside a cell.

## Colour and transparency

graphitty sends RGB for `Rgb888`, `Rgb565`, and `Gray8` frames. It converts
`Rgba8888`, `Bgra8888`, and `Indexed8` to RGBA and preserves straight alpha.
For example, a half-transparent red pixel is `[255, 0, 0, 128]` in RGBA.
The terminal composites it over the content beneath the image.
`Surface::background` has no effect on Kitty uploads.

## Compression

Enable the `kitty-compression` Cargo feature to send lossless zlib data
(`o=z`). Leave compression disabled unless the terminal accepts compressed
uploads and, if you use partial updates, compressed frame edits. A successful
`Probe` reply only confirms a plain RGB upload.

Choose a policy after selecting the backend and before creating the stream.
This works with `select_auto` too. Other backends ignore the setting.

```rust
# #[cfg(feature = "kitty-compression")]
# fn compressed(terminal: &graphitty::Capabilities) -> Result<(), Box<dyn std::error::Error>> {
use graphitty::{Backend, Compression, SurfaceStream};

let backend = terminal.select(Backend::Kitty, &[])?
    .with_kitty_compression(Compression::Auto);
let stream = SurfaceStream::with_backend(backend)?;
# Ok(())
# }
```

- `Disabled` sends raw pixels. This remains the default with the feature enabled.
- `Auto` tries fast compression on uploads and edits of at least 256 bytes
  each, measured in RGB or RGBA bytes before Base64 encoding.
- `Fast` also tries small updates. This can help with sprites on a slow link.
- `Best` uses the highest zlib compression level. It can take considerably
  more CPU time on noisy images.

graphitty first compares edits with a full upload using uncompressed sizes.
It compresses each chosen block independently and keeps it only if the
complete command sequence shrinks, including Base64 and chunk headers.
If the edits exceed the output limit, graphitty can retry with a single
compressed upload.

The encoder budgets 512 KiB of working memory for the compressor, plus
temporary storage for one compressed block. It uses raw pixels if there
is too little room for compression. The output limit applies to the bytes
actually queued, including any placement commands.

## Partial updates

Enable `partial_updates` only if the terminal can edit the root frame
(`a=f,r=1`) and replace its pixels (`X=1`). Replacement matters when a
pixel becomes transparent. Blending a transparent pixel over the previous
one would leave it visible.

A one-cell RGB edit worked in Kitty and Ghostty. In WezTerm the edit
only appeared after a new placement. All three tested Konsole builds
kept showing the old pixels. Use `partial_updates: false` on the tested
WezTerm and Konsole builds.

Supply damage in source pixels. graphitty maps the changed rectangles into
the uploaded image and compares the cost of editing them with a complete
upload and placement. With edits disabled, graphitty still applies source
patches and sends the resulting image in full.

If the terminal loses an image or its placement, call
`stream.invalidate_surface(id)?` and present the frame again. This forces
a fresh upload and placement. A regional edit requires the stored image.

## Confinement

Reserve both screen space and image IDs. graphitty checks the surface
rectangles within a stream. The terminal also has an image namespace that
other programs can use, even when drawing in unrelated cells.

`SurfaceStream::with_backend` assigns IDs starting at 1. When sharing a
terminal, agree on a disjoint range and pass it to `with_kitty_ids`.
Each surface takes the lowest free number for both its image and placement.
`kitty_id(id)` returns that number. If all numbers are in use, `add_surface`
returns `SurfaceError::KittyIdsExhausted`.

Uploading to an existing image ID replaces its pixels and removes its
placements. Keep IDs separate from other producers and from any images
left behind by an earlier stream. Also check the screen bounds and how
the terminal handles scaling and offsets near the edges of a reservation.

## Moving and clearing

A placement with the same image and placement IDs replaces the old one.
When the pixels are still valid and the upload dimensions stay the same,
`reconfigure_surface` can reuse the stored image, even across a resize.
Finish any pending bytes and drain `next_presentation` as in the example.
Both reservations remain in use until the transfer completes.

With cleanup enabled, `remove_surface(id)` queues deletion of that placement
and requests release of its image data. Call `write_to` to send the command.
The number becomes available again after the last byte, or immediately
for an undrawn surface. `ShutdownMode::Clear` deletes all remaining owned
placements. Cleanup describes what disappears from the display. The
terminal can retain image data, even after a successful write. For
example, references in scrollback may keep the data alive.

## Performance

Uncompressed uploads carry three bytes per RGB pixel or four per RGBA pixel
before Base64 encoding. graphitty sends up to 4,096 Base64 characters per
chunk. A 160×144 RGB frame takes 92,160 Base64 characters plus the protocol
commands. For a moving image with fixed content, changing the placement
avoids that transfer. For a moving object within a larger frame, root
frame edits can save most of it.

## Terminal compatibility

Kitty, Ghostty, WezTerm, and Konsole displayed movement, resizing,
recovery after deletion, and cleanup correctly. After cleanup, Kitty and
Ghostty returned `ENOENT` for both deleted image IDs. WezTerm gave no
reply and only the unrelated image could still be placed. Konsole let
us place both deleted images again ([KDE bug 530447]). See the
[terminal compatibility matrix][compatibility] for builds and settings.

[compatibility]: compatibility.md
[KDE bug 530447]: https://bugs.kde.org/show_bug.cgi?id=530447

- If the first frame appears but later changes do not, try disabling frame
  edits. graphitty suppresses command replies (`q=2`), so a completed write
  only tells you the writer accepted the bytes.
- If a magnified image has soft edges, check the terminal's filtering.
  The screenshot tests use large source images because magnifying a single
  pixel in Kitty blended its edges with the transparent texture border.
  For precise pixel art, supply the desired pixel dimensions and use
  `Scale::Native`.

## References

- [Kitty terminal graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/)
