# Harbour Light

The [Rust example](../gameboy.rs) embeds a [160×144 PNG](harbour.png)
from _Harbour Light_, a single-screen Game Boy demo. The artwork is
released under the [Unlicense](../../LICENSE). The example runs without
the ROM, an emulator, or the Game Boy toolchain.

## Draw the frame

Run from the repository root in an empty terminal at least 82 columns wide
and 40 rows high. Choose a backend your terminal supports.

```sh
cargo run --example gameboy -- half-blocks
cargo run --example gameboy -- octants
cargo run --example gameboy -- kitty
cargo run --example gameboy -- sixel 6x13
```

- Text modes use true colour and single-column glyphs. You can also use
  `spaces`, `quadrants`, `sextants`, or `braille`.
- Kitty needs direct RGBA uploads and image ID 42 free.
- SIXEL needs cursor-relative drawing and 16 colour registers. Replace
  `6x13` with your cell width and height in pixels. On Unix, try
  `cargo run --example diagnose` to check the cell size.

For Kitty terminals that support [zlib uploads](../../docs/kitty.md#compression),
try the same frame with `auto`, `fast`, or `best`.

```sh
cargo run --features kitty-compression --example gameboy -- kitty auto
```

Each backend receives the same 160×144 indexed frame. The example maps
the PNG colours to four shade indices in light-to-dark order, then uses
`Scale::Stretch` to fill 80×36 cells. Cells twice as tall as they are wide
preserve the original aspect ratio. Half-blocks sample 80×72 pixels.
Octants sample all 160×144 pixels but can show only two colours per cell.

The [README comparison](../../README.md#one-game-boy-frame-four-backends)
uses 84×42 terminal windows with Liberation Mono at 10 pt. Both Kitty
0.51.1 and xterm 411 reported 8×16 pixel cells. We captured just the
80×36 cells occupied by the image. For SIXEL we used xterm in VT340
mode with private colour registers and ran the example with `sixel 8x16`.
