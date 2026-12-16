//! Cell-positioned SIXEL transfers. Each colour plane overprints one six-row band.
mod cleanup;
mod palette;

pub(crate) use cleanup::clear;

use self::palette::Palette;
use crate::{
    CellMetrics, CellRect, EncodeError, FrameView, LimitError, PixelRect, Placement, Presentation,
    SelectedBackend, bounded_text::BoundedText, damage, sampling::Axis,
};
use std::fmt::{self, Write};

type Column = [u8; 6];

pub(crate) const fn geometry(
    placement: Placement,
    backend: SelectedBackend,
) -> Result<(usize, usize, CellMetrics), EncodeError> {
    let (
        Placement::Pixels {
            x,
            y,
            width,
            height,
        },
        Some(cell),
    ) = (placement, backend.cell_metrics())
    else {
        return Err(EncodeError::UnsupportedPlacement);
    };
    if !x.is_multiple_of(cell.width) || !y.is_multiple_of(cell.height) {
        return Err(EncodeError::UnsupportedPlacement);
    }

    Ok((width, height, cell))
}

pub(crate) fn encode(
    update: &mut Presentation<'_>,
    backend: SelectedBackend,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let (width, height, cell) = geometry(update.placement(), backend)?;
    let frame = update.prepared.frame.view();
    let layout = frame.layout();
    let depth = backend.features().colour_depth;
    let mut raster = Raster {
        frame,
        palette: Palette::new(frame, depth, update.background())?,
        x: Axis {
            source: layout.width,
            samples: width,
        },
        y: Axis {
            source: layout.height,
            samples: height,
        },
        origin: update.cells,
        cell,
        available: update.available,
        // A smaller raster can leave stale pixels even when it still
        // occupies exactly the same cells. Erase before redrawing overlaps.
        clear: update.previous_footprint.and_then(|(old, cells)| {
            (backend.features().cleanup && old != update.placement()).then_some(cells)
        }),
    };
    let full = PixelRect {
        x: 0,
        y: 0,
        width: layout.width,
        height: layout.height,
    };
    // Crossing the exact-colour limit changes the rendering of pixels
    // outside the source damage. Repaint the entire image in that case.
    if raster.clear.is_none()
        && backend.features().partial_updates
        && let Some(rects) = &mut update.prepared.rectangles
        && let Some(old) = &update.state.committed
        && raster.palette.reduced()
            == Palette::new(old.view(), depth, update.state.surface.background)?.reduced()
    {
        rects.retain(|&r| {
            let area = raster.project(r);
            area.width != 0 && area.height != 0
        });
        if rects.is_empty() {
            return Ok((Vec::new(), 0));
        }
        damage::coalesce(rects, |r| raster.project(r));
        if let Some(transfer) = raster.partial(rects, full, update.max_output)? {
            return Ok(transfer);
        }
    }
    let (out, commands) = raster.render(&[full], update.max_output, false)?;
    update.prepared.rectangles = None;
    Ok((out.text.into_bytes(), commands))
}

struct Raster<'a> {
    frame: FrameView<'a>,
    palette: Palette,
    x: Axis,
    y: Axis,
    origin: CellRect,
    cell: CellMetrics,
    available: usize,
    clear: Option<CellRect>,
}

// The cursor can only start at a cell boundary. Each control string
// starts its own six-row bands, even when the cell height is not a
// multiple of six. Never extend the last cell beyond the image.
fn span(axis: &Axis, start: usize, end: usize, cell: usize) -> (usize, usize) {
    let first = axis.boundary(start);
    let last = axis.boundary(end);
    let origin = first.strict_sub(first.strict_rem(cell));
    if first == last {
        return (origin, 0);
    }
    let edge = last.div_ceil(cell).saturating_mul(cell).min(axis.samples);
    (origin, edge.strict_sub(origin))
}

impl Raster<'_> {
    fn project(&self, rect: PixelRect) -> PixelRect {
        let (x, width) = span(&self.x, rect.x, rect.right(), self.cell.width);
        let (y, height) = span(&self.y, rect.y, rect.bottom(), self.cell.height);
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn partial(
        &mut self,
        rects: &[PixelRect],
        full: PixelRect,
        max: usize,
    ) -> Result<Option<(Vec<u8>, u64)>, EncodeError> {
        if let [only] = rects
            && self.project(*only) == self.project(full)
        {
            return Ok(None);
        }
        // Measure without retaining two transfers. A full redraw wins
        // ties and can stop as soon as it exceeds the partial byte cost.
        let size = match self.render(rects, max, true) {
            Ok((cost, _)) => cost.len(),
            Err(EncodeError::Limit(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        // Every band needs a register, data, and a band separator (or ST).
        if self.y.samples.div_ceil(6).saturating_mul(4) <= size {
            match self.render(&[full], size, true) {
                Ok(_) => return Ok(None),
                Err(EncodeError::Limit(_)) => {}
                Err(error) => return Err(error),
            }
        }
        let (out, commands) = self.render(rects, max, false)?;
        Ok(Some((out.text.into_bytes(), commands)))
    }

    fn render(
        &mut self,
        rects: &[PixelRect],
        max: usize,
        measure: bool,
    ) -> Result<(BoundedText, u64), EncodeError> {
        let width = rects
            .iter()
            .map(|&r| self.project(r).width)
            .max()
            .unwrap_or(0);
        let memory = EncodeError::Limit(LimitError::WorkingBytes);
        let scratch = width.checked_mul(size_of::<Column>()).ok_or(memory)?;
        let available = self.available.checked_sub(scratch).ok_or(memory)?;
        let mut out = if measure {
            BoundedText::new(max.min(available), LimitError::OutputBytes, true)
        } else {
            BoundedText::bounded(max, available)
        };
        let mut commands = if let Some(cells) = self.clear {
            cleanup::blank(&mut out, cells)?
        } else {
            0
        };
        let mut band = Vec::<Column>::new();
        band.try_reserve_exact(width).map_err(|_| memory)?;
        band.resize(width, [0; 6]);
        for &rect in rects {
            let area = self.project(rect);
            self.draw(&mut out, band.split_at_mut(area.width).0, area)?;
            commands = commands.saturating_add(2);
        }
        Ok((out, commands))
    }

    fn draw(
        &mut self,
        out: &mut BoundedText,
        band: &mut [Column],
        area: PixelRect,
    ) -> Result<(), EncodeError> {
        let width = area.width;
        let height = area.height;
        let row = self
            .origin
            .row
            .strict_add(area.y.strict_div(self.cell.height))
            .strict_add(1);
        let column = self
            .origin
            .column
            .strict_add(area.x.strict_div(self.cell.width))
            .strict_add(1);
        // P2=1 leaves unset bits alone, including below the final short band.
        write!(out, "\x1b[{row};{column}H\x1bP0;1;0q\"1;1;{width};{height}")
            .map_err(|_| EncodeError::Limit(out.limit))?;
        let mut defined = [false; 256];
        for top in (0..height).step_by(6) {
            let rows = height.strict_sub(top).min(6);
            // Skip leading and trailing blank spans without scanning the
            // whole width once per register on sparse bands.
            let mut spans = [(width, 0); 256];
            for (x, values) in band.iter_mut().enumerate() {
                let sx = self.x.pixel(area.x.strict_add(x));
                for (bit, value) in values.iter_mut().take(rows).enumerate() {
                    *value = self.palette.sample(
                        self.frame,
                        sx,
                        self.y.pixel(area.y.strict_add(top).strict_add(bit)),
                    )?;
                    let (start, end) = spans
                        .get_mut(usize::from(*value))
                        .ok_or(EncodeError::UnsupportedPlacement)?;
                    *start = (*start).min(x);
                    *end = x.strict_add(1);
                }
            }
            let mut separator = if top == 0 { "" } else { "-" };
            for ((index, (start, end)), known) in (0..=u8::MAX).zip(spans).zip(&mut defined) {
                if end == 0 {
                    continue;
                }
                write!(out, "{separator}#{index}").map_err(|_| EncodeError::Limit(out.limit))?;
                if !*known {
                    let [r, g, b] = self.palette.percentages(index)?;
                    // WezTerm keeps the previous register selected after a definition.
                    write!(out, ";2;{r};{g};{b}#{index}")
                        .map_err(|_| EncodeError::Limit(out.limit))?;
                    *known = true;
                }
                let columns = band
                    .get(start..end)
                    .ok_or(EncodeError::UnsupportedPlacement)?;
                plane(out, columns, rows, index, start)
                    .map_err(|_| EncodeError::Limit(out.limit))?;
                separator = "$";
            }
        }
        out.write_str("\x1b\\")
            .map_err(|_| EncodeError::Limit(out.limit))?;
        Ok(())
    }
}

fn plane(
    out: &mut BoundedText,
    band: &[Column],
    rows: usize,
    index: u8,
    start: usize,
) -> fmt::Result {
    let mut previous = 0;
    let mut count = start;
    for column in band {
        let mut mask = 0_u8;
        for (bit, &colour) in column.iter().take(rows).enumerate() {
            if colour == index {
                mask |= 1 << bit;
            }
        }
        if mask != previous {
            run(out, previous, count)?;
            previous = mask;
            count = 0;
        }
        count = count.strict_add(1);
    }
    run(out, previous, count)
}

fn run(out: &mut BoundedText, mask: u8, mut count: usize) -> fmt::Result {
    let glyph = char::from(b'?'.strict_add(mask));
    while count > 3 {
        let repeat = count.min(255);
        write!(out, "!{repeat}{glyph}")?;
        count = count.strict_sub(repeat);
    }
    for _ in 0..count {
        out.write_char(glyph)?;
    }
    Ok(())
}
