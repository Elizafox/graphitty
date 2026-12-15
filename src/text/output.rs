use super::{colour::Colour, fit::Cell, glyph::glyph};
use crate::{Backend, CellRect, bounded_text::BoundedText};
use std::fmt::{self, Write};

pub(super) struct Output {
    pub(super) buffer: BoundedText,
    pub(super) commands: u64,
    fg: Option<Colour>,
    bg: Option<Colour>,
    next: Option<(usize, usize)>,
}

impl Write for Output {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.buffer.write_str(s)
    }
}

impl Output {
    pub(super) const fn new(buffer: BoundedText) -> Self {
        Self {
            buffer,
            commands: 0,
            fg: None,
            bg: None,
            next: None,
        }
    }

    fn move_to(&mut self, column: usize, row: usize) -> fmt::Result {
        write!(self, "\x1b[{};{}H", row.strict_add(1), column.strict_add(1))?;
        self.commands = self.commands.saturating_add(1);
        Ok(())
    }

    // ECH erases a bounded span without advancing the cursor or wrapping
    // at the right edge. Reset first so erasure uses the default background.
    pub(super) fn clear(&mut self, regions: impl Iterator<Item = CellRect>) -> fmt::Result {
        for (index, area) in regions.enumerate() {
            if index == 0 {
                self.write_str("\x1b[0m")?;
                self.commands = self.commands.saturating_add(1);
            }
            for row in area.row..area.row.strict_add(area.rows) {
                self.move_to(area.column, row)?;
                write!(self, "\x1b[{}X", area.columns)?;
                self.commands = self.commands.saturating_add(1);
            }
        }

        Ok(())
    }

    pub(super) fn cell(
        &mut self,
        column: usize,
        row: usize,
        backend: Backend,
        cell: Cell,
    ) -> fmt::Result {
        let moved = self.next != Some((column, row));
        if moved {
            self.move_to(column, row)?;
        }
        self.next = Some((column.strict_add(1), row));

        // Complementary blocks allow us to reuse either text colour.
        // Braille dots must keep their orientation, even in a solid cell.
        let blocks = !matches!(backend, Backend::Braille | Backend::ColouredSpaces);
        let (glyph, fg, bg) = if cell.fg == cell.bg {
            if blocks && self.bg != Some(cell.fg) && self.fg == Some(cell.fg) {
                ('█', self.fg, self.bg)
            } else {
                (' ', self.fg, Some(cell.bg))
            }
        } else if blocks && (self.fg == Some(cell.bg) || self.bg == Some(cell.fg)) {
            (glyph(backend, !cell.mask), Some(cell.bg), Some(cell.fg))
        } else {
            (glyph(backend, cell.mask), Some(cell.fg), Some(cell.bg))
        };

        let changed = self.fg != fg || self.bg != bg;
        if changed {
            self.write_str("\x1b[")?;

            let initial = self.fg.is_none() && self.bg.is_none();
            if initial {
                self.write_str("0;")?;
            }

            if let Some(colour) = fg.filter(|_| self.fg != fg) {
                colour.parameters(self, true)?;
            }

            if let Some(colour) = bg.filter(|_| self.bg != bg) {
                if self.fg != fg {
                    self.write_char(';')?;
                }
                colour.parameters(self, false)?;
            }

            self.write_char('m')?;
            self.fg = fg;
            self.bg = bg;
            self.commands = self.commands.saturating_add(1);
        }

        if moved || changed {
            // Adjacent glyphs with the same attributes form one text run.
            self.commands = self.commands.saturating_add(1);
        }

        self.write_char(glyph)
    }

    pub(super) fn finish(&mut self, right: usize) -> fmt::Result {
        if let Some((next, _)) = self.next {
            self.write_str("\x1b[0m")?;
            self.commands = self.commands.saturating_add(1);
            // A glyph in the last column may leave delayed wrap armed.
            // CHA cancels it without changing modes or advancing to another row.
            if next == right {
                write!(self, "\x1b[{right}G")?;
                self.commands = self.commands.saturating_add(1);
            }
        }

        Ok(())
    }
}
