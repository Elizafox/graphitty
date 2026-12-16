# Terminal compatibility

These results apply to the versions, fonts, and settings below, tested on
Linux under Xwayland. Check your configuration before filling in
`Capabilities`. A probe cannot check glyph widths, scrolling, or whether
drawing changes a neighbouring image. Run `cargo run --example diagnose`
for a quick visual check or [repeat the screenshot tests][tests] in an
isolated session.

## Graphics

**Pass** means all nine [screenshot checks][tests] passed, including
movement, resizing, recovery after erasure, surface removal, reuse, and
cleanup. For Kitty graphics, a pass also requires the expected replies
when placing the image IDs again. **No reply** and **No flag** describe
probe results only. A dash means untested.

| Terminal | [Kitty graphics][kitty] | [SIXEL][sixel] |
| --- | --- | --- |
| Kitty 0.51.1 | Pass | No flag |
| Ghostty 1.4.0 | Pass | No flag |
| WezTerm `20261213_151505_e404ea20` | Visual checks passed, no placement replies | Pass with mode 1070 set or reset |
| xterm 411 | No reply | Pass with private registers and a spare row |
| Konsole 26.12.0 and 26.08.3 | Cleared images still available by ID | Erased neighbouring text |
| Konsole 23.08.5 (Qt 5) | Cleared images still available by ID | Erased neighbouring text, cleanup failed |
| GNOME Console 51.0 | No reply | No flag |
| Black Box 0.15.2 | No reply | No flag |
| Eterm 0.9.6 | No reply | — |
| tmux 3.8 in Kitty | No image | Placeholder |
| tmux 3.8 in xterm | No image | Solid fill only tested |
| GNU Screen 5.0.2 in Kitty | Commands visible as text | Commands visible as text |
| Windows Terminal | — | — |
| PuTTY | — | — |

### Kitty placement and editing

These checks use a two-pixel horizontal offset, a three-pixel vertical
offset, and a one-cell edit to an existing RGB image. After removing the
image, we tried placing its ID again alongside a second, untouched image.

| Terminal | Pixel offsets | Root frame edit | Placement removed | Removed ID displayed again |
| --- | --- | --- | --- | --- |
| Kitty | Pass | Pass | Yes | No |
| Ghostty | Pass | Pass | Yes | No |
| WezTerm | Pass | Stale until another placement | Yes | No |
| Konsole 26.12.0, 26.08.3, and 23.08.5 | Pass | No visible change | Yes | Yes |

Leave `partial_updates` off for Kitty graphics on the tested WezTerm and
Konsole builds. Full uploads worked. In WezTerm the old placement
remained unchanged for five seconds. Placing the same image again made
the edit visible in both places.

## Text

**Pass** means the `text` example drew the expected rings in 32×8 cells
at the backend's sample resolution. **Fail** means some samples were
wrong or glyphs were missing. The example uses true colour (RGB). For
the rows marked **16**, we used `ColourDepth::Colours16` because the RGB
output was incorrect.

| Terminal | Colour | [Spaces][coloured-spaces] | [Half-blocks][half-blocks] | [Quadrants][quadrants] | [Sextants][sextants] | [Octants][octants] | [Braille][braille] |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Kitty | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| Ghostty | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| WezTerm | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| xterm, default font | RGB | Pass | Pass | Pass | Fail | Fail | Pass |
| Konsole 26.12.0, 26.08.3, and 23.08.5 | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| GNOME Console | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| Black Box | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| VTE 0.84.1 (GTK 3) | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| VTE 0.28.2 (GTK 2) | 16 | Pass | Pass | Pass | Pass | Fail | Pass |
| Eterm | 16 | Pass | Fail | Fail | Fail | Fail | Fail |
| tmux in Kitty | RGB | Pass | Pass | Pass | Pass | Pass | Pass |
| Screen in Kitty | 16 | Pass | Pass | Pass | Pass | Pass | Pass |

The rings exercise a subset of the glyphs. We also checked every mask
from each [text backend][text] against its rendered pixels and queried
the cursor position after each glyph. All masks drew correctly and
advanced one column in Kitty, Ghostty, WezTerm, all three Konsole
builds, and both multiplexers in Kitty.

In xterm, every glyph advanced one column even when the font lacked it.
With the default font, 59 of 64 sextant patterns and 237 of 256 octant
patterns failed, both directly and through tmux. With `-fn fixed`, only
coloured spaces passed the full set. Windows Terminal and PuTTY remain
untested.

## Kitty and Ghostty

Kitty ran with `--config NONE` and the X11 display backend. Ghostty ran
with its GTK single-instance mode disabled. Both used Noto Sans Mono
on black. Kitty had 9×20 pixel cells in a 71×20 grid and Ghostty had
10×22 pixel cells in a 68×20 grid.

Both terminals accepted direct RGB uploads with `C=1` and separate image
IDs. After `ShutdownMode::Clear`, both owned IDs returned `ENOENT` and
an unrelated image could still be placed.

## WezTerm

WezTerm used the built-in JetBrains Mono font on black, with 10×22 pixel
cells. The nine screenshot checks used a 48×18 grid and the additional
checks used 80×24. It accepted the Kitty RGB query and advertised
SIXEL. After Kitty cleanup, only the unrelated image could be placed
again. WezTerm sent none of the `ENOENT` or `OK` replies the test expects
at that point.

WezTerm needs an explicit register selection after each SIXEL colour
definition. Without it, the first six pixel rows of a solid red image
appeared green. With the selection, all nine checks passed in 16 colours
with mode 1070 both set and reset. Modes 80 and 8452 were reset.
In a fresh window, a one-cell patch preserved the neighbouring image,
and drawing in the bottom-right cell left the screen in place.

## xterm

xterm ran in VT340 mode with 6×13 pixel cells. The nine screenshot checks
used a 40×14 grid and the other checks used 40×18.

With `xterm -u8`, the default ISO 10646 Misc Fixed font drew `▀` and `▄`
correctly, but some sextants and octants appeared as missing-glyph boxes.
With `xterm -u8 -fn fixed`, both half-blocks became boxes too. The
[half-block screenshot test][tests] still passed with `fixed` because
the solid rectangles use spaces with coloured backgrounds. Use the
[two-cell example][half-blocks] to check both glyphs.

The SIXEL checks used 16 colours. A one-cell patch worked
and cleanup with spaces preserved the neighbouring graphic. With the DEC
private modes below, `Confinement::Strict` held when the last row of the
scrolling region was left free. Drawing into the bottom-right cell
scrolled the screen.

| Mode | Tested setting | Effect of changing it |
| --- | --- | --- |
| 80 | Reset for cursor-relative drawing | Setting it moved the image to the screen origin. |
| 1070 | Set for private colour registers | With shared registers, redefining a colour changed an earlier image on refresh. |
| 8452 | Reset | Untested with this mode set. |

## Konsole

All three builds used the default profile with Noto Sans Mono and 8×18 pixel
cells in a 110×28 grid. **Prefer Kitty graphics for moving images.**
All nine visual checks passed. After cleanup, all three builds
returned `OK` for the deleted image IDs and could display the images again
([KDE bug 530447]).

**Use `Confinement::BestEffort` for SIXEL.** All three builds erased one
column of text immediately to the right of a 16-colour raster, across
its full height ([KDE bug 530450]). A 23-pixel raster erased the same
cells as a 24-pixel raster. Leaving a spare column or repainting the
border after drawing worked on all three builds. See the
[SIXEL guide][sixel] for layout advice.

Drawing in the last row scrolled the screen even away from the right
edge. Disabling autowrap or requesting mode 8452 did not help. Leaving
the last row free prevented scrolling.

One-cell SIXEL patches worked on all three builds. Cleanup differed.

| Version | Spaces | Erase character (ECH) |
| --- | --- | --- |
| 26.12.0 and 26.08.3 | Removed only the covered image | Also removed a neighbouring graphic ([KDE bug 530448]) |
| 23.08.5 | Left the old image visible | Left the old image visible |

On 23.08.5, set `cleanup: false` for SIXEL. Clearing the entire display
with `CSI 2 J` removed the graphics. Use this only if your application
owns the screen and can redraw everything.

## VTE and Eterm

GNOME Console and Black Box used VTE 0.84.1 with GTK 4 and their default
fonts. GNOME Console had 9×20 pixel cells in an 80×24 grid and Black Box
had 10×23 pixel cells in a 70×17 grid.

We also sent the text directly to the GTK 2 and GTK 3 VTE widgets using
Noto Sans Mono 12, 10×23 pixel cells, and a 56×20 grid. On GTK 2, some
octant glyphs left gaps in the rings.

Eterm used `-F fixed` with 6×13 pixel cells in a 56×20 grid. Only coloured
spaces worked there.

## Multiplexers

These checks used clean sessions without custom configuration or
passthrough wrappers. The outer terminal matters even if the probe
replies are identical. The `auto` example uses text through multiplexers
until the application has verified the entire connection.

- **tmux** advertised SIXEL and gave no Kitty query reply in both
  terminals. In Kitty (`TERM=xterm-kitty`, 9×20 pixel cells), a 4×1-cell
  red raster appeared as the text `SIXEL IMAGE (4x1)`. In xterm (VT340,
  private registers, 6×13 pixel cells), the same fill drew a red rectangle.
  We did not check confinement or cleanup through tmux.
- **Screen** could not find the `xterm-kitty` terminfo entry on the test
  system. We started Kitty with `-o term=xterm-256color` and ran Screen
  with `-c /dev/null`. Screen set `TERM=screen.xterm-256color` inside.
  Use 16-colour text in this configuration.

[kitty]: kitty.md
[sixel]: sixel.md
[text]: text.md
[half-blocks]: half-blocks.md
[coloured-spaces]: coloured-spaces.md
[quadrants]: quadrants.md
[sextants]: sextants.md
[octants]: octants.md
[braille]: braille.md
[tests]: ../tests/terminal/README.md
[KDE bug 530447]: https://bugs.kde.org/show_bug.cgi?id=530447
[KDE bug 530448]: https://bugs.kde.org/show_bug.cgi?id=530448
[KDE bug 530450]: https://bugs.kde.org/show_bug.cgi?id=530450
