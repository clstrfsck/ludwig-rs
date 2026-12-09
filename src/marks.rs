//! Named marks in a frame.
//!
//! Marks are stored as anchors into the rope, so every edit moves them by the
//! same rule regardless of which command made it.

use std::collections::HashMap;

use crate::anchor::{Anchor, Bias, Edit, EditKind};

/// A unique identifier for a mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkId {
    Dot,
    Equals,
    Modified,
    Numbered(u8),
    /// Dynamically allocated span boundary mark. IDs are monotone and never reused.
    SpanBound(u32),
}

pub(crate) const NUMBERED_MARK_RANGE: std::ops::RangeInclusive<u8> = 1u8..=9u8;

/// A mark at an insertion point ends up after the inserted text, as dot does.
const MARK_BIAS: Bias = Bias::After;

/// Manages all marks in a frame.
#[derive(Debug, Clone)]
pub struct MarkSet {
    marks: HashMap<MarkId, Anchor>,
}

impl Default for MarkSet {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkSet {
    /// Create a mark set holding only dot, at the start of the rope.
    pub fn new() -> Self {
        let mut marks = HashMap::new();
        marks.insert(MarkId::Dot, Anchor::new(0, 0, MARK_BIAS));
        Self { marks }
    }

    /// Get a mark by ID.
    pub fn get(&self, id: MarkId) -> Option<Anchor> {
        self.marks.get(&id).copied()
    }

    /// Place a mark `offset` chars into the rope and `overhang` columns past
    /// that point in virtual space. Numbered marks outside 1..=9 are ignored.
    pub fn set(&mut self, id: MarkId, offset: usize, overhang: usize) {
        if let MarkId::Numbered(n) = id
            && !NUMBERED_MARK_RANGE.contains(&n)
        {
            return;
        }
        self.marks
            .insert(id, Anchor::new(offset, overhang, MARK_BIAS));
    }

    /// Remove a mark. Dot cannot be removed.
    pub fn unset(&mut self, id: MarkId) {
        if id != MarkId::Dot {
            self.marks.remove(&id);
        }
    }

    /// Get the dot anchor.
    pub fn dot(&self) -> Anchor {
        self.marks[&MarkId::Dot]
    }

    /// Iterate over every mark that is set.
    pub fn iter(&self) -> impl Iterator<Item = (MarkId, Anchor)> + '_ {
        self.marks.iter().map(|(&id, &anchor)| (id, anchor))
    }

    /// Move every mark to account for `edit`.
    pub fn apply(&mut self, edit: &Edit, kind: EditKind) {
        for anchor in self.marks.values_mut() {
            anchor.apply(edit, kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(marks: &MarkSet, id: MarkId) -> (usize, usize) {
        let a = marks.get(id).unwrap();
        (a.offset, a.overhang)
    }

    #[test]
    fn new_set_has_only_dot_at_start() {
        let marks = MarkSet::new();
        assert_eq!(at(&marks, MarkId::Dot), (0, 0));
        assert_eq!(marks.iter().count(), 1);
    }

    #[test]
    fn out_of_range_numbered_marks_are_ignored() {
        let mut marks = MarkSet::new();
        marks.set(MarkId::Numbered(0), 4, 0);
        marks.set(MarkId::Numbered(10), 4, 0);
        marks.set(MarkId::Numbered(9), 4, 0);
        assert_eq!(marks.get(MarkId::Numbered(0)), None);
        assert_eq!(marks.get(MarkId::Numbered(10)), None);
        assert_eq!(at(&marks, MarkId::Numbered(9)), (4, 0));
    }

    #[test]
    fn dot_cannot_be_unset() {
        let mut marks = MarkSet::new();
        marks.unset(MarkId::Dot);
        assert!(marks.get(MarkId::Dot).is_some());
    }

    #[test]
    fn insert_moves_marks_at_and_after_the_insertion_point() {
        let mut marks = MarkSet::new();
        marks.set(MarkId::Dot, 5, 0);
        marks.set(MarkId::Numbered(1), 3, 0);
        marks.set(MarkId::Numbered(2), 2, 0);
        marks.apply(
            &Edit {
                start: 3,
                old_len: 0,
                new_len: 4,
            },
            EditKind::Text,
        );
        assert_eq!(at(&marks, MarkId::Dot), (9, 0));
        assert_eq!(at(&marks, MarkId::Numbered(1)), (7, 0));
        assert_eq!(at(&marks, MarkId::Numbered(2)), (2, 0));
    }

    #[test]
    fn delete_collapses_marks_inside_the_range() {
        let mut marks = MarkSet::new();
        marks.set(MarkId::Dot, 10, 0);
        marks.set(MarkId::Numbered(1), 4, 2);
        marks.set(MarkId::Numbered(2), 6, 1);
        marks.set(MarkId::Numbered(3), 3, 0);
        marks.apply(
            &Edit {
                start: 3,
                old_len: 3,
                new_len: 0,
            },
            EditKind::Text,
        );
        assert_eq!(at(&marks, MarkId::Dot), (7, 0));
        assert_eq!(at(&marks, MarkId::Numbered(1)), (3, 0));
        assert_eq!(at(&marks, MarkId::Numbered(2)), (3, 1));
        assert_eq!(at(&marks, MarkId::Numbered(3)), (3, 0));
    }

    #[test]
    fn padding_keeps_the_virtual_column() {
        let mut marks = MarkSet::new();
        marks.set(MarkId::Dot, 3, 6);
        marks.apply(
            &Edit {
                start: 3,
                old_len: 0,
                new_len: 4,
            },
            EditKind::Padding,
        );
        assert_eq!(at(&marks, MarkId::Dot), (7, 2));
    }
}
