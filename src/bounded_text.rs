use crate::LimitError;
use std::fmt::{self, Write};

/// Grow geometrically up to the exact budget. Formatting directly into the
/// transfer avoids an additional row buffer or per-command allocations.
pub(crate) struct BoundedText {
    measured: Option<usize>,
    pub(crate) text: String,
    budget: usize,
    pub(crate) limit: LimitError,
}

impl Write for BoundedText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let required = self.len().checked_add(s.len()).ok_or(fmt::Error)?;
        if required > self.budget {
            return Err(fmt::Error);
        }
        if let Some(count) = &mut self.measured {
            *count = required;
            return Ok(());
        }
        if required > self.text.capacity() {
            let target = self
                .text
                .capacity()
                .saturating_mul(2)
                .max(required)
                .min(self.budget);
            self.text
                .try_reserve_exact(target.strict_sub(self.text.len()))
                .map_err(|_| {
                    self.limit = LimitError::WorkingBytes;
                    fmt::Error
                })?;
        }
        self.text.push_str(s);
        Ok(())
    }
}

impl BoundedText {
    pub(crate) fn bounded(max_output: usize, available: usize) -> Self {
        let limit = if max_output <= available {
            LimitError::OutputBytes
        } else {
            LimitError::WorkingBytes
        };
        Self::new(max_output.min(available), limit, false)
    }

    pub(crate) fn len(&self) -> usize {
        self.measured.unwrap_or(self.text.len())
    }

    pub(crate) const fn new(budget: usize, limit: LimitError, measure: bool) -> Self {
        Self {
            text: String::new(),
            measured: if measure { Some(0) } else { None },
            budget,
            limit,
        }
    }
}
