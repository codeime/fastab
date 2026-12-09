//! Defines the Row type which makes up lines in the grid.

use std::cmp::{max, min};
use std::ops::{Index, IndexMut, Range, RangeBounds, RangeFrom, RangeFull, RangeTo, RangeToInclusive};
use std::slice;

use crate::grid::GridCell;
use crate::index::Column;

/// Sorted `(column, combining_marks)` table, boxed behind an `Option` on `Row`
/// so ordinary rows without combining marks pay only 8 bytes (null pointer)
/// instead of an inline 48-byte `HashMap`.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct SparseZerowidth(Vec<(usize, Vec<char>)>);

/// A row in the grid.
#[derive(Default, Clone, Debug)]
pub struct Row<T> {
    inner: Vec<T>,

    /// Maximum number of occupied entries.
    ///
    /// This is the upper bound on the number of elements in the row, which have been modified
    /// since the last reset. All cells after this point are guaranteed to be equal.
    pub(crate) occ: usize,

    /// Combining marks for cells in this row, stored sparsely per row rather
    /// than adding an 8-byte pointer to every cell.
    zerowidth: Option<Box<SparseZerowidth>>,
}

impl<T: PartialEq> PartialEq for Row<T> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner && self.zerowidth == other.zerowidth
    }
}

impl<T: Clone + Default> Row<T> {
    /// Create a new terminal row.
    pub fn new(columns: usize) -> Row<T> {
        debug_assert!(columns >= 1);

        Row {
            inner: vec![T::default(); columns],
            occ: 0,
            zerowidth: None,
        }
    }

    /// Increase the number of columns in the row.
    #[inline]
    pub fn grow(&mut self, columns: usize) {
        if self.inner.len() >= columns {
            return;
        }

        self.inner.resize_with(columns, T::default);
    }

    /// Reduce the number of columns in the row.
    ///
    /// This will return all non-empty cells that were removed.
    pub fn shrink(&mut self, columns: usize) -> Option<Vec<T>>
    where
        T: GridCell,
    {
        if self.inner.len() <= columns {
            return None;
        }

        if let Some(entries) = self.zerowidth.as_deref_mut() {
            entries.0.retain(|&(col, _)| col < columns);
            if entries.0.is_empty() {
                self.zerowidth = None;
            }
        }

        // Split off cells for a new row.
        let mut new_row = self.inner.split_off(columns);
        let index = new_row.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1);
        new_row.truncate(index);

        self.occ = min(self.occ, columns);

        if new_row.is_empty() { None } else { Some(new_row) }
    }

    /// Reset all cells in the row to the `template` cell.
    #[inline]
    pub fn reset(&mut self, template: &T)
    where
        T: GridCell,
    {
        debug_assert!(!self.inner.is_empty());

        // Reset every dirty cell in the row.
        for item in &mut self.inner[0..self.occ] {
            item.reset(template);
        }

        self.occ = 0;
        self.zerowidth = None;
    }
}

impl<T> Row<T> {
    /// Reclaim a former wide row only after reflow has finished. Keep some
    /// headroom so ordinary resize oscillation does not reallocate each row.
    pub(super) fn shrink_excess_capacity(&mut self) {
        let len = self.inner.len();
        // Reclaim once spare capacity exceeds 50%, retaining 25% headroom.
        // Separate small-row floors also keep one-column oscillation inside
        // the retained allocation instead of repeatedly shrinking and growing.
        let threshold = len.saturating_add(max(len / 2, 8));
        if self.inner.capacity() > threshold {
            self.inner.shrink_to(len.saturating_add(max(len / 4, 4)));
        }
    }

    #[inline]
    pub fn from_vec(vec: Vec<T>, occ: usize) -> Row<T> {
        Row {
            inner: vec,
            occ,
            zerowidth: None,
        }
    }

    #[inline]
    pub fn has_any_zerowidth(&self) -> bool {
        self.zerowidth.is_some()
    }

    #[inline]
    pub fn zerowidth(&self, col: Column) -> Option<&[char]> {
        let entries = self.zerowidth.as_deref()?;
        let idx = entries.0.binary_search_by_key(&col.0, |&(c, _)| c).ok()?;
        Some(entries.0[idx].1.as_slice())
    }

    #[inline]
    pub fn has_zerowidth(&self, col: Column) -> bool {
        self.zerowidth(col).is_some_and(|chars| !chars.is_empty())
    }

    #[inline]
    pub fn push_zerowidth(&mut self, col: Column, c: char) {
        self.occ = max(self.occ, col.0 + 1);
        let entries = self
            .zerowidth
            .get_or_insert_with(|| Box::new(SparseZerowidth(Vec::new())));
        match entries.0.binary_search_by_key(&col.0, |&(existing, _)| existing) {
            Ok(idx) => entries.0[idx].1.push(c),
            Err(idx) => entries.0.insert(idx, (col.0, vec![c])),
        }
    }

    #[inline]
    pub fn clear_zerowidth(&mut self, col: Column) {
        if let Some(entries) = self.zerowidth.as_deref_mut()
            && let Ok(idx) = entries.0.binary_search_by_key(&col.0, |&(existing, _)| existing)
        {
            entries.0.remove(idx);
            if entries.0.is_empty() {
                self.zerowidth = None;
            }
        }
    }

    #[inline]
    pub fn clear_zerowidth_range<R: RangeBounds<usize>>(&mut self, range: R) {
        if let Some(entries) = self.zerowidth.as_deref_mut() {
            entries.0.retain(|&(col, _)| !range.contains(&col));
            if entries.0.is_empty() {
                self.zerowidth = None;
            }
        }
    }

    #[inline]
    pub fn clear_all_zerowidth(&mut self) {
        self.zerowidth = None;
    }

    #[inline]
    pub fn shift_zerowidth_right(&mut self, from_col: usize, count: usize) {
        if count == 0 {
            return;
        }
        let len = self.inner.len();
        if let Some(entries) = self.zerowidth.as_deref_mut() {
            entries.0.retain_mut(|(col, _)| {
                if *col < from_col {
                    true
                } else if let Some(new_col) = col.checked_add(count).filter(|&c| c < len) {
                    *col = new_col;
                    true
                } else {
                    false
                }
            });
            if entries.0.is_empty() {
                self.zerowidth = None;
            }
        }
    }

    #[inline]
    pub fn shift_zerowidth_left(&mut self, from_col: usize, count: usize) {
        if count == 0 {
            return;
        }
        let cut_end = from_col.saturating_add(count);
        if let Some(entries) = self.zerowidth.as_deref_mut() {
            entries.0.retain_mut(|(col, _)| {
                if *col < from_col {
                    true
                } else if *col >= cut_end {
                    *col -= count;
                    true
                } else {
                    false
                }
            });
            if entries.0.is_empty() {
                self.zerowidth = None;
            }
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    #[inline]
    pub fn last(&self) -> Option<&T> {
        self.inner.last()
    }

    #[inline]
    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.occ = self.inner.len();
        self.inner.last_mut()
    }

    #[inline]
    pub fn append(&mut self, vec: &mut Vec<T>)
    where
        T: GridCell,
    {
        self.occ += vec.len();
        self.inner.append(vec);
    }

    #[inline]
    pub fn append_front(&mut self, mut vec: Vec<T>) {
        self.occ += vec.len();

        vec.append(&mut self.inner);
        self.inner = vec;
    }

    /// Check if all cells in the row are empty.
    #[inline]
    pub fn is_clear(&self) -> bool
    where
        T: GridCell,
    {
        self.zerowidth.is_none() && self.inner.iter().all(GridCell::is_empty)
    }

    #[inline]
    pub fn front_split_off(&mut self, at: usize) -> Vec<T> {
        self.occ = self.occ.saturating_sub(at);
        self.shift_zerowidth_left(0, at);

        let mut split = self.inner.split_off(at);
        std::mem::swap(&mut split, &mut self.inner);
        split
    }

    #[inline]
    pub fn get(&self, column: Column) -> Option<&T> {
        self.inner.get(column.0)
    }
}

impl<'a, T> IntoIterator for &'a mut Row<T> {
    type IntoIter = slice::IterMut<'a, T>;
    type Item = &'a mut T;

    #[inline]
    fn into_iter(self) -> slice::IterMut<'a, T> {
        self.occ = self.len();
        self.inner.iter_mut()
    }
}

impl<T> Index<Column> for Row<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: Column) -> &T {
        &self.inner[index.0]
    }
}

impl<T> IndexMut<Column> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: Column) -> &mut T {
        self.occ = max(self.occ, *index + 1);
        &mut self.inner[index.0]
    }
}

impl<T> Index<Range<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: Range<Column>) -> &[T] {
        &self.inner[(index.start.0)..(index.end.0)]
    }
}

impl<T> IndexMut<Range<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: Range<Column>) -> &mut [T] {
        self.occ = max(self.occ, *index.end);
        &mut self.inner[(index.start.0)..(index.end.0)]
    }
}

impl<T> Index<RangeTo<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeTo<Column>) -> &[T] {
        &self.inner[..(index.end.0)]
    }
}

impl<T> IndexMut<RangeTo<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeTo<Column>) -> &mut [T] {
        self.occ = max(self.occ, *index.end);
        &mut self.inner[..(index.end.0)]
    }
}

impl<T> Index<RangeFrom<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeFrom<Column>) -> &[T] {
        &self.inner[(index.start.0)..]
    }
}

impl<T> IndexMut<RangeFrom<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeFrom<Column>) -> &mut [T] {
        self.occ = self.len();
        &mut self.inner[(index.start.0)..]
    }
}

impl<T> Index<RangeFull> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, _: RangeFull) -> &[T] {
        &self.inner[..]
    }
}

impl<T> IndexMut<RangeFull> for Row<T> {
    #[inline]
    fn index_mut(&mut self, _: RangeFull) -> &mut [T] {
        self.occ = self.len();
        &mut self.inner[..]
    }
}

impl<T> Index<RangeToInclusive<Column>> for Row<T> {
    type Output = [T];

    #[inline]
    fn index(&self, index: RangeToInclusive<Column>) -> &[T] {
        &self.inner[..=(index.end.0)]
    }
}

impl<T> IndexMut<RangeToInclusive<Column>> for Row<T> {
    #[inline]
    fn index_mut(&mut self, index: RangeToInclusive<Column>) -> &mut [T] {
        self.occ = max(self.occ, *index.end + 1);
        &mut self.inner[..=(index.end.0)]
    }
}

#[cfg(test)]
mod tests {
    use crate::grid::{Dimensions, Grid};
    use crate::index::{Column, Line, Point};
    use crate::term::cell::Cell;

    #[test]
    fn shrink_columns_reclaims_moderately_wide_surviving_rows() {
        for reflow in [false, true] {
            let mut grid = Grid::<Cell>::new(2, 220, 1);
            grid.scroll_up(&(Line(0)..Line(2)), 1);
            let lines = [Line(-1), Line(0), Line(1)];
            for (line, character) in lines.into_iter().zip(['h', 'a', 'b']) {
                grid[line][Column(0)].c = character;
                grid[line].push_zerowidth(Column(0), '\u{301}');
            }
            grid.cursor.point = Point::new(Line(1), Column(2));
            grid.saved_cursor.point = Point::new(Line(0), Column(3));
            let cursor = grid.cursor.clone();
            let saved_cursor = grid.saved_cursor.clone();
            let before: Vec<_> = lines
                .iter()
                .map(|line| {
                    let row = &grid[*line];
                    (row.inner[..140].to_vec(), row.occ, row.inner.capacity())
                })
                .collect();

            grid.resize(reflow, 2, 140);

            assert_eq!(grid.history_size(), 1);
            assert_eq!(grid.total_lines(), 3);
            assert_eq!(grid.max_scroll_limit, 1);
            assert_eq!(grid.cursor, cursor);
            assert_eq!(grid.saved_cursor, saved_cursor);
            for (line, (cells, occ, old_capacity)) in lines.into_iter().zip(before) {
                let row = &grid[line];
                assert_eq!(row.inner, cells);
                assert_eq!(row.occ, occ);
                assert!(row.inner.capacity() >= 140);
                assert!(row.inner.capacity() < old_capacity);
            }
        }
    }

    #[test]
    fn one_column_resize_oscillation_reuses_surviving_row_allocation() {
        for reflow in [false, true] {
            for columns in [1, 140] {
                let mut grid = Grid::<Cell>::new(1, 220, 0);
                grid[Line(0)][Column(0)].c = 'x';
                grid.resize(reflow, 1, columns);
                let capacity = grid[Line(0)].inner.capacity();
                let allocation = grid[Line(0)].inner.as_ptr();

                for _ in 0..16 {
                    for width in [columns + 1, columns] {
                        grid.resize(reflow, 1, width);
                        let row = &grid[Line(0)];
                        assert_eq!(row.len(), width);
                        assert_eq!(row.inner.capacity(), capacity);
                        assert_eq!(row.inner.as_ptr(), allocation);
                        assert_eq!(row[Column(0)].c, 'x');
                    }
                }
            }
        }
    }

    #[test]
    fn row_size_stays_compact() {
        assert_eq!(std::mem::size_of::<super::Row<Cell>>(), 40);
    }
}
