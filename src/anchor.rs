//! Anchors: positions in the rope that move with edits.

/// Which way an anchor goes when text is inserted exactly at it, or when
/// the text around it is replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bias {
    #[allow(dead_code)]
    Before,
    After,
}

/// A char offset into the rope, a count of columns beyond the end of the
/// line (virtual space), and a bias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub offset: usize,
    pub overhang: usize,
    pub bias: Bias,
}

/// One change to the buffer: `old_len` chars at `start` replaced by
/// `new_len` chars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
}

impl Edit {
    pub fn end(&self) -> usize {
        self.start + self.old_len
    }

    /// The edit that undoes this one.
    #[cfg(test)]
    pub fn inverse(&self) -> Edit {
        Edit {
            start: self.start,
            old_len: self.new_len,
            new_len: self.old_len,
        }
    }
}

/// How an edit relates to the text it changes, which decides how anchors
/// move across it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    /// Text inserted, deleted or replaced.
    Text,
    /// Trailing spaces converted to or from virtual space.
    Padding,
    /// Chars replaced one for one.
    Overwrite,
}

impl Anchor {
    pub fn new(offset: usize, overhang: usize, bias: Bias) -> Self {
        Anchor {
            offset,
            overhang,
            bias,
        }
    }

    /// Moves the anchor for `e` according to `kind`.
    pub fn apply(&mut self, e: &Edit, kind: EditKind) {
        match kind {
            EditKind::Text => self.transform(e),
            EditKind::Padding => self.transform_padding(e),
            EditKind::Overwrite => self.transform_overwrite(e),
        }
    }

    /// Moves the anchor for an ordinary text edit. An anchor inside the
    /// replaced text, or at a pure insertion point, goes to the side its bias
    /// selects; replacing text under it discards its overhang.
    pub fn transform(&mut self, e: &Edit) {
        let end = e.end();
        if self.offset < e.start {
            return;
        }
        if self.offset > end || (self.offset == end && e.old_len > 0) {
            self.offset = self.offset - e.old_len + e.new_len;
            return;
        }
        if e.old_len > 0 {
            self.overhang = 0;
        }
        self.offset = match self.bias {
            Bias::Before => e.start,
            Bias::After => e.start + e.new_len,
        };
    }

    /// Moves the anchor for an edit that converts between trailing spaces and
    /// virtual space, keeping its screen column unchanged.
    pub fn transform_padding(&mut self, e: &Edit) {
        let end = e.end();
        if self.offset < e.start {
            return;
        }
        if self.offset > end {
            self.offset = self.offset - e.old_len + e.new_len;
            return;
        }
        let cols = (self.offset - e.start) + self.overhang;
        let real = cols.min(e.new_len);
        self.offset = e.start + real;
        self.overhang = cols - real;
    }

    /// Moves the anchor for an edit that replaces chars one for one; any
    /// length difference is treated as an ordinary edit of the tail.
    pub fn transform_overwrite(&mut self, e: &Edit) {
        let same = e.old_len.min(e.new_len);
        if self.offset < e.start + same {
            return;
        }
        self.transform(&Edit {
            start: e.start + same,
            old_len: e.old_len - same,
            new_len: e.new_len - same,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn bias() -> impl Strategy<Value = Bias> {
        prop_oneof![Just(Bias::Before), Just(Bias::After)]
    }

    fn anchor() -> impl Strategy<Value = Anchor> {
        (0usize..200, 0usize..20, bias()).prop_map(|(o, h, b)| Anchor::new(o, h, b))
    }

    fn edit() -> impl Strategy<Value = Edit> {
        (0usize..200, 0usize..30, 0usize..30).prop_map(|(start, old_len, new_len)| Edit {
            start,
            old_len,
            new_len,
        })
    }

    proptest! {
        #[test]
        fn text_inverse_restores_anchors_outside_edit(a in anchor(), e in edit()) {
            prop_assume!(a.offset < e.start || a.offset > e.end());
            let mut b = a;
            b.transform(&e);
            b.transform(&e.inverse());
            prop_assert_eq!(a, b);
        }

        #[test]
        fn text_preserves_order(a in anchor(), c in anchor(), e in edit()) {
            prop_assume!(a.bias == c.bias);
            let (lo, hi) = if (a.offset, a.overhang) <= (c.offset, c.overhang) { (a, c) } else { (c, a) };
            let (mut lo2, mut hi2) = (lo, hi);
            lo2.transform(&e);
            hi2.transform(&e);
            prop_assert!(lo2.offset <= hi2.offset);
        }

        #[test]
        fn pad_then_unpad_restores_anchors(a in anchor(), start in 0usize..200, n in 0usize..30) {
            let pad = Edit { start, old_len: 0, new_len: n };
            let mut b = a;
            b.transform_padding(&pad);
            b.transform_padding(&pad.inverse());
            prop_assert_eq!(a, b);
        }

        #[test]
        fn equal_length_overwrite_moves_nothing(a in anchor(), start in 0usize..200, n in 0usize..30) {
            let mut b = a;
            b.transform_overwrite(&Edit { start, old_len: n, new_len: n });
            prop_assert_eq!(a, b);
        }

        #[test]
        fn empty_edit_moves_nothing(a in anchor(), start in 0usize..200) {
            let e = Edit { start, old_len: 0, new_len: 0 };
            for f in [Anchor::transform, Anchor::transform_padding, Anchor::transform_overwrite] {
                let mut b = a;
                f(&mut b, &e);
                prop_assert_eq!(a, b);
            }
        }
    }

    #[test]
    fn insert_at_anchor_follows_bias() {
        let e = Edit {
            start: 5,
            old_len: 0,
            new_len: 3,
        };
        let mut before = Anchor::new(5, 0, Bias::Before);
        let mut after = Anchor::new(5, 0, Bias::After);
        before.transform(&e);
        after.transform(&e);
        assert_eq!(before.offset, 5);
        assert_eq!(after.offset, 8);
    }

    #[test]
    fn padding_splits_overhang() {
        let pad = Edit {
            start: 3,
            old_len: 0,
            new_len: 6,
        };
        let cases = [(6, 9, 0), (10, 9, 4), (2, 5, 0), (0, 3, 0)];
        for (overhang, offset, rest) in cases {
            let mut a = Anchor::new(3, overhang, Bias::After);
            a.transform_padding(&pad);
            assert_eq!((a.offset, a.overhang), (offset, rest));
        }
    }

    #[test]
    fn design_example_round_trip() {
        let mut dot = Anchor::new(3, 6, Bias::After);
        dot.transform_padding(&Edit {
            start: 3,
            old_len: 0,
            new_len: 6,
        });
        assert_eq!((dot.offset, dot.overhang), (9, 0));
        dot.transform(&Edit {
            start: 9,
            old_len: 0,
            new_len: 1,
        });
        assert_eq!(dot.offset, 10);
        dot.transform(&Edit {
            start: 9,
            old_len: 1,
            new_len: 0,
        });
        assert_eq!(dot.offset, 9);
        dot.transform_padding(&Edit {
            start: 3,
            old_len: 6,
            new_len: 0,
        });
        assert_eq!((dot.offset, dot.overhang), (3, 6));
    }

    #[test]
    fn overwrite_keeps_marks_on_replaced_chars() {
        let mut a = Anchor::new(4, 0, Bias::After);
        a.transform_overwrite(&Edit {
            start: 2,
            old_len: 4,
            new_len: 4,
        });
        assert_eq!(a.offset, 4);
        let mut tail = Anchor::new(10, 0, Bias::After);
        tail.transform_overwrite(&Edit {
            start: 2,
            old_len: 4,
            new_len: 7,
        });
        assert_eq!(tail.offset, 13);
    }
}
