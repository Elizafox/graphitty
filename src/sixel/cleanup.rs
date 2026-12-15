use crate::{CellRect, EncodeError, bounded_text::BoundedText};
use std::fmt::Write;

// Konsole 26.08.3 ECH also removed unrelated SIXEL graphics further
// along the row. Spaces restrict the writes to the old footprint.
pub(super) fn blank(out: &mut BoundedText, cells: CellRect) -> Result<u64, EncodeError> {
    let column = cells.column.strict_add(1);
    let top = cells.row.strict_add(1);
    out.write_str("\x1b[0m")
        .map_err(|_| EncodeError::Limit(out.limit))?;
    for offset in 0..cells.rows {
        let row = top.strict_add(offset);

        write!(out, "\x1b[{row};{column}H").map_err(|_| EncodeError::Limit(out.limit))?;

        for _ in 0..cells.columns {
            out.write_char(' ')
                .map_err(|_| EncodeError::Limit(out.limit))?;
        }
    }

    // Cancel delayed wrap even when the final space hit the right margin.
    write!(out, "\x1b[{top};{column}H").map_err(|_| EncodeError::Limit(out.limit))?;

    Ok((cells.rows as u64).saturating_mul(2).saturating_add(2))
}

pub(crate) fn clear(
    cells: CellRect,
    max_output: usize,
    available: usize,
) -> Result<(Vec<u8>, u64), EncodeError> {
    let mut out = BoundedText::bounded(max_output, available);
    let commands = blank(&mut out, cells)?;
    Ok((out.text.into_bytes(), commands))
}
