//! ANSI text rendering with one to eight samples per terminal cell.

mod colour;
mod fit;
mod glyph;
mod output;

use self::{fit::Cell, output::Output};
use crate::{
    Backend, ColourDepth, EncodeError, FrameView, LimitError, PixelRect, Placement, Presentation,
    SelectedBackend, bounded_text::BoundedText, damage, sampling::Axis,
};

pub(super) struct Raster<'a> {
    frame: FrameView<'a>,
    backend: Backend,
    depth: ColourDepth,
    background: [u8; 3],
    column: usize,
    row: usize,
    across: usize,
    down: usize,
    x: Axis,
    y: Axis,
}

fn sample_count(size: usize, per_cell: usize, cell_size: usize) -> Result<usize, EncodeError> {
    let count = (size as u128)
        .strict_mul(per_cell as u128)
        .div_ceil(cell_size as u128);
    usize::try_from(count).map_err(|_| EncodeError::UnsupportedPlacement)
}

impl<'a> Raster<'a> {
    pub(super) fn new(
        frame: FrameView<'a>,
        placement: Placement,
        backend: SelectedBackend,
        background: [u8; 3],
    ) -> Result<Self, EncodeError> {
        let (across, down) = backend
            .backend()
            .samples_per_cell()
            .ok_or(EncodeError::UnsupportedPlacement)?;
        let (column, row, width, height) = match placement {
            Placement::Cells(cells) => (
                cells.column,
                cells.row,
                sample_count(cells.columns, across, 1)?,
                sample_count(cells.rows, down, 1)?,
            ),
            Placement::Pixels {
                x,
                y,
                width,
                height,
            } => {
                let cell = backend
                    .cell_metrics()
                    .ok_or(EncodeError::UnsupportedPlacement)?;
                if !x.is_multiple_of(cell.width) || !y.is_multiple_of(cell.height) {
                    return Err(EncodeError::UnsupportedPlacement);
                }
                (
                    x.strict_div(cell.width),
                    y.strict_div(cell.height),
                    sample_count(width, across, cell.width)?,
                    sample_count(height, down, cell.height)?,
                )
            }
        };

        let layout = frame.layout();

        Ok(Self {
            frame,
            backend: backend.backend(),
            depth: backend.features().colour_depth,
            background,
            column,
            row,
            across,
            down,
            x: Axis {
                source: layout.width,
                samples: width,
            },
            y: Axis {
                source: layout.height,
                samples: height,
            },
        })
    }

    fn cell(&self, frame: FrameView<'_>, column: usize, row: usize) -> Result<Cell, EncodeError> {
        let left = column.strict_mul(self.across);
        let top = row.strict_mul(self.down);
        let mut samples = [self.background; 8];
        let count = self.across.strict_mul(self.down);
        let samples = samples.split_at_mut(count).0;
        for (dy, line) in samples.chunks_exact_mut(self.across).enumerate() {
            if dy >= self.y.samples.strict_sub(top) {
                break;
            }
            let y = self.y.pixel(top.strict_add(dy));
            for (dx, rgb) in line
                .iter_mut()
                .take(self.x.samples.strict_sub(left))
                .enumerate()
            {
                let x = self.x.pixel(left.strict_add(dx));
                *rgb = frame
                    .pixel_over(x, y, self.background)
                    .ok_or(EncodeError::UnsupportedPlacement)?;
            }
        }

        Ok(Cell::new(
            self.backend,
            samples,
            self.depth,
            self.background,
        ))
    }

    // A change to any sample can alter both fitted colours and the glyph.
    fn visible_change(&self, old: FrameView<'_>, rect: PixelRect) -> Result<bool, EncodeError> {
        let cells = self.cells(rect);
        for row in cells.y..cells.bottom() {
            for column in cells.x..cells.right() {
                if self.cell(old, column, row)? != self.cell(self.frame, column, row)? {
                    return Ok(true);
                }
            }
        }

        Ok(false)
    }

    const fn cells(&self, rect: PixelRect) -> PixelRect {
        // Round outwards only after checking for an unsampled interval.
        const fn span(start: usize, end: usize, step: usize) -> (usize, usize) {
            let cell = start.strict_div(step);
            let len = if start == end {
                0
            } else {
                end.div_ceil(step).strict_sub(cell)
            };
            (cell, len)
        }
        let (x, width) = span(
            self.x.boundary(rect.x),
            self.x.boundary(rect.right()),
            self.across,
        );
        let (y, height) = span(
            self.y.boundary(rect.y),
            self.y.boundary(rect.bottom()),
            self.down,
        );

        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn draw(&self, out: &mut Output, rect: PixelRect) -> Result<(), EncodeError> {
        let cells = self.cells(rect);
        for row in cells.y..cells.bottom() {
            for column in cells.x..cells.right() {
                out.cell(
                    self.column.strict_add(column),
                    self.row.strict_add(row),
                    self.backend,
                    self.cell(self.frame, column, row)?,
                )
                .map_err(|_| EncodeError::Limit(out.buffer.limit))?;
            }
        }

        Ok(())
    }

    fn render(&self, mut out: Output, regions: &[PixelRect]) -> Result<Output, EncodeError> {
        for &rect in regions {
            self.draw(&mut out, rect)?;
        }
        out.finish(self.column.strict_add(self.x.samples.div_ceil(self.across)))
            .map_err(|_| EncodeError::Limit(out.buffer.limit))?;

        Ok(out)
    }

    fn partial(
        &self,
        rects: &[PixelRect],
        image: PixelRect,
        budget: usize,
        limit: LimitError,
    ) -> Result<Option<Output>, EncodeError> {
        if let [rect] = rects
            && self.cells(*rect) == self.cells(image)
        {
            return Ok(None);
        }

        // Each full row requires at least a six-byte CUP and one byte per
        // cell, plus a final reset. Count formatted bytes only if a full
        // transfer could win, stopping at the partial byte cost.
        let minimum = self
            .x
            .samples
            .div_ceil(self.across)
            .saturating_add(6)
            .saturating_mul(self.y.samples.div_ceil(self.down))
            .saturating_add(4);
        let partial = match self.render(Output::new(BoundedText::new(budget, limit, false)), rects)
        {
            Ok(out) => out,
            Err(EncodeError::Limit(_)) if minimum <= budget => return Ok(None),
            Err(error) => return Err(error),
        };
        let size = partial.buffer.len();
        if minimum <= size {
            match self.render(
                Output::new(BoundedText::new(size, LimitError::OutputBytes, true)),
                &[image],
            ) {
                Ok(cost) if cost.buffer.len() < size || cost.commands <= partial.commands => {
                    return Ok(None);
                }
                Ok(_) | Err(EncodeError::Limit(LimitError::OutputBytes)) => {}
                Err(error) => return Err(error),
            }
        }

        Ok(Some(partial))
    }
}

pub(super) fn clear(
    cells: crate::CellRect,
    max_output: usize,
    available: usize,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let mut out = Output::new(BoundedText::bounded(max_output, available));
    out.clear(std::iter::once(cells))
        .map_err(|_| EncodeError::Limit(out.buffer.limit))?;
    Ok((out.buffer.text.into_bytes(), out.commands))
}

pub(super) fn encode(
    update: &mut Presentation<'_>,
    backend: SelectedBackend,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let raster = Raster::new(
        update.prepared.frame.view(),
        update.placement(),
        backend,
        update.background(),
    )?;
    let mut out = Output::new(BoundedText::bounded(update.max_output, update.available));
    let budget = update.output_budget();
    let full = PixelRect {
        x: 0,
        y: 0,
        width: raster.x.source,
        height: raster.y.source,
    };
    let regions = &mut update.prepared.rectangles;
    if update.prepared.automatic
        && let Some(old) = update.state.committed.as_ref()
    {
        let mut visible = false;
        for &rect in regions.as_deref().unwrap_or(&[full]) {
            if raster.visible_change(old.view(), rect)? {
                visible = true;
                break;
            }
        }
        if !visible {
            return Ok((Vec::new(), 0));
        }
    }

    if let Some(rects) = regions {
        rects.retain(|&r| {
            let cells = raster.cells(r);
            cells.width != 0 && cells.height != 0
        });
        damage::coalesce(rects, |r| raster.cells(r));
        if let Some(out) = raster.partial(rects, full, budget, out.buffer.limit)? {
            return Ok((out.buffer.text.into_bytes(), out.commands));
        }
    }

    if backend.features().cleanup {
        out.clear(update.vacated_cells())
            .map_err(|_| EncodeError::Limit(out.buffer.limit))?;
    }

    let out = raster.render(out, &[full])?;
    update.prepared.rectangles = None;

    Ok((out.buffer.text.into_bytes(), out.commands))
}
