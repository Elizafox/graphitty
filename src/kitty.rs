mod transfer;

#[cfg(feature = "kitty-compression")]
pub use transfer::Compression;

use crate::{
    CellMetrics, EncodeError, FrameLayout, LimitError, Placement, Presentation, SelectedBackend,
};
use std::io::{Cursor, Write};

const END: &str = "\x1b\\";

pub(crate) fn encode(
    update: &mut Presentation<'_>,
    backend: SelectedBackend,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let id = update.state.kitty_id.ok_or(EncodeError::NoBackend)?;
    let metrics = backend.cell_metrics();
    let frame = update.frame();
    let layout = frame.layout();
    let target = Target::new(update.placement(), layout, metrics)?;
    let cells = update.cells;
    let row = cells.row.strict_add(1);
    let column = cells.column.strict_add(1);
    // Kitty numeric fields are unsigned 32-bit values. Never queue an
    // upload whose placement would require a truncated coordinate.
    for value in [
        row,
        column,
        cells.columns,
        cells.rows,
        target.x,
        target.y,
        target.upload.0,
        target.upload.1,
    ] {
        u32::try_from(value).map_err(|_| EncodeError::UnsupportedPlacement)?;
    }

    let mut command = Cursor::new([0_u8; 192]);
    write!(
        command,
        "\x1b[{row};{column}H\x1b_Ga=p,i={id},p={id},C=1,q=2"
    )
    .map_err(|_| EncodeError::UnsupportedPlacement)?;

    if target.scale {
        write!(command, ",c={},r={}", cells.columns, cells.rows)
            .map_err(|_| EncodeError::UnsupportedPlacement)?;
    }

    if target.x != 0 || target.y != 0 {
        write!(command, ",X={},Y={}", target.x, target.y)
            .map_err(|_| EncodeError::UnsupportedPlacement)?;
    }

    command
        .write_all(END.as_bytes())
        .map_err(|_| EncodeError::UnsupportedPlacement)?;

    let len = usize::try_from(command.position()).map_err(|_| EncodeError::UnsupportedPlacement)?;
    let suffix = command.get_ref().split_at(len).0;
    let previous = update
        .prepared
        .reuse_from
        .map(|p| Target::new(p, layout, metrics))
        .transpose()?;

    // A put with the same (image, placement) pair moves the old placement.
    // A new upload implicitly removes it, so both paths need just one put.
    let (mut bytes, commands) = if previous.is_some_and(|old| old.upload == target.upload) {
        (
            reserve(len, update.max_output, update.available)?.into_bytes(),
            0,
        )
    } else {
        let raster = transfer::Raster::new(
            update.prepared.frame.view(),
            target.upload,
            id,
            #[cfg(feature = "kitty-compression")]
            backend.compression,
        );
        if backend.features().partial_updates
            && let Some(regions) = &mut update.prepared.rectangles
            && let Some(edits) = raster.edits(regions, len, update.max_output, update.available)?
        {
            return Ok(edits);
        }
        raster.upload(len, update.max_output, update.available)?
    };

    bytes.extend_from_slice(suffix);
    update.prepared.rectangles = None;

    Ok((bytes, commands.strict_add(2)))
}

struct Target {
    upload: (usize, usize),
    scale: bool,
    x: usize,
    y: usize,
}

impl Target {
    fn new(
        placement: Placement,
        layout: FrameLayout,
        metrics: Option<CellMetrics>,
    ) -> Result<Self, EncodeError> {
        let mut target = Self {
            upload: (layout.width, layout.height),
            scale: true,
            x: 0,
            y: 0,
        };
        if let Placement::Pixels {
            x,
            y,
            width,
            height,
        } = placement
        {
            let cell = metrics.ok_or(EncodeError::UnsupportedPlacement)?;
            target.x = x.strict_rem(cell.width);
            target.y = y.strict_rem(cell.height);
            // Kitty c/r specify the far cell edges, whereas X/Y inset only
            // the near edges. Native-size display can end inside a cell.
            if (width, height) == target.upload
                || !x.strict_add(width).is_multiple_of(cell.width)
                || !y.strict_add(height).is_multiple_of(cell.height)
            {
                target.scale = false;
                target.upload = (width, height);
            }
        }

        Ok(target)
    }
}

fn reserve(size: usize, max_output: usize, available: usize) -> Result<String, EncodeError> {
    if size > max_output {
        return Err(EncodeError::Limit(LimitError::OutputBytes));
    }

    if size > available {
        return Err(EncodeError::Limit(LimitError::WorkingBytes));
    }

    let mut output = String::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| EncodeError::Limit(LimitError::WorkingBytes))?;

    Ok(output)
}

pub(crate) fn clear(
    id: u32,
    max_output: usize,
    available: usize,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let mut command = Cursor::new([0_u8; 64]);
    write!(command, "\x1b_Ga=d,d=I,i={id},p={id},q=2{END}")
        .map_err(|_| EncodeError::UnsupportedPlacement)?;

    let len = usize::try_from(command.position()).map_err(|_| EncodeError::UnsupportedPlacement)?;
    let mut bytes = reserve(len, max_output, available)?.into_bytes();
    bytes.extend_from_slice(command.get_ref().split_at(len).0);

    Ok((bytes, 1))
}
