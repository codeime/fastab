use bitflags::bitflags;

use crate::grid::{self, GridCell};
use crate::index::Column;

bitflags! {
    /// Structural layout flags needed for headless edit-buffer tracking.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
    pub struct ShellFlags: u8 {
        const WRAPLINE                  = 0b0000_0001;
        const WIDE_CHAR                 = 0b0000_0010;
        const WIDE_CHAR_SPACER          = 0b0000_0100;
        const LEADING_WIDE_CHAR_SPACER  = 0b0000_1000;
    }
}

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
    pub struct FigFlags: u8 {
        const IN_PROMPT     = 0b0000_0001;
        const IN_SUGGESTION = 0b0000_0010;
    }
}

/// Compact 8-byte `Copy` cell for headless terminal buffer tracking.
///
/// Rendering attributes (`fg`/`bg`/SGR styles) live only on `Term`'s single
/// cursor pen so autosuggestion colors are classified into `FigFlags` at write
/// time without multiplying per-cell memory across every terminal tab.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Cell {
    pub c: char,
    pub flags: ShellFlags,
    pub fig_flags: FigFlags,
}

impl Default for Cell {
    #[inline]
    fn default() -> Cell {
        Cell {
            c: ' ',
            flags: ShellFlags::empty(),
            fig_flags: FigFlags::empty(),
        }
    }
}

impl Cell {
    /// Remove all wide char data from a cell.
    #[inline]
    pub fn clear_wide(&mut self) {
        self.flags.remove(ShellFlags::WIDE_CHAR);
        self.c = ' ';
    }
}

impl GridCell for Cell {
    #[inline]
    fn is_empty(&self) -> bool {
        (self.c == ' ' || self.c == '\t')
            && !self
                .flags
                .intersects(ShellFlags::WRAPLINE | ShellFlags::WIDE_CHAR_SPACER | ShellFlags::LEADING_WIDE_CHAR_SPACER)
    }

    #[inline]
    fn flags(&self) -> &ShellFlags {
        &self.flags
    }

    #[inline]
    fn flags_mut(&mut self) -> &mut ShellFlags {
        &mut self.flags
    }

    #[inline]
    fn reset(&mut self, _template: &Self) {
        *self = Cell::default();
    }
}

/// Get the length of occupied cells in a line.
pub trait LineLength {
    /// Calculate the occupied line length.
    fn line_length(&self) -> Column;
}

impl LineLength for grid::Row<Cell> {
    fn line_length(&self) -> Column {
        let mut length = Column(0);

        if self.is_empty() {
            return length;
        }

        if self[Column(self.len() - 1)].flags.contains(ShellFlags::WRAPLINE) {
            return Column(self.len());
        }

        for (index, cell) in self[..].iter().rev().enumerate() {
            if cell.c != ' ' || self.has_zerowidth(Column(self.len() - 1 - index)) {
                length = Column(self.len() - index);
                break;
            }
        }

        length
    }
}

#[cfg(test)]
mod tests {
    use std::mem;

    use super::{Cell, LineLength};
    use crate::grid::Row;
    use crate::index::Column;

    #[test]
    fn cell_is_8_bytes_and_copy() {
        assert_eq!(mem::size_of::<Cell>(), 8);
    }

    #[test]
    fn line_length_works() {
        let mut row = Row::<Cell>::new(10);
        row[Column(5)].c = 'a';

        assert_eq!(row.line_length(), Column(6));
    }

    #[test]
    fn line_length_works_with_wrapline() {
        let mut row = Row::<Cell>::new(10);
        row[Column(9)].flags.insert(super::ShellFlags::WRAPLINE);

        assert_eq!(row.line_length(), Column(10));
    }
}
