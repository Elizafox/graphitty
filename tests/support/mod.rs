//! Scripted transport shared by output and presentation tests.

use std::collections::VecDeque;
use std::io::{self, Write};

/// Each step supplies the exact result of one write, including deliberately
/// invalid counts. Once the script runs out, writes accept the whole slice.
#[derive(Default)]
pub(super) struct Writer {
    pub(super) steps: VecDeque<io::Result<usize>>,
    pub(super) received: Vec<u8>,
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.steps.pop_front().unwrap_or(Ok(bytes.len()))?;
        if let Some(prefix) = bytes.get(..count) {
            self.received.extend_from_slice(prefix);
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("the caller owns flushing"))
    }
}
