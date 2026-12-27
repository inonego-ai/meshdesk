//! Boxes around places, in a tree of halves that finds the few of them near something without a look at each.

use std::ops::Range;

use crate::vec3::*;

/// The box around some points: where it begins and ends along each axis.
pub type Span = (V3, V3);

/// Around no place at all. It touches nothing.
const EMPTY: Span = ([f64::MAX; 3], [f64::MIN; 3]);

/// The box around the points, and so much more on every side.
pub fn span(points: &[usize], co: &[V3], more: f64) -> Span {
    let one = |v: &usize| (co[*v].map(|x| x - more), co[*v].map(|x| x + more));
    points.iter().map(one).fold(EMPTY, around)
}

/// The box around both.
pub fn around(one: Span, other: Span) -> Span {
    let along = |k: usize| (one.0[k].min(other.0[k]), one.1[k].max(other.1[k]));
    ([0, 1, 2].map(|k| along(k).0), [0, 1, 2].map(|k| along(k).1))
}

fn touch(one: &Span, other: &Span) -> bool {
    (0..3).all(|k| one.0[k] <= other.1[k] && one.1[k] >= other.0[k])
}

/// How many things a branch that is not parted any further holds at most.
const LEAF: usize = 4;

struct Branch {
    span: Span,
    /// Which of the things are in it.
    own: Range<usize>,
    /// The number of the branch that comes after all those within this one.
    next: usize,
}

/// What a branch is made of.
pub enum Within {
    /// The numbers of its two halves.
    Halves([usize; 2]),
    /// The things in it, as it is not parted any further.
    Things(Range<usize>),
}

/// Things that take up room, parted into halves of equally many again and again. Unlike cells of one size it holds as
/// few of them together where they are small and close as elsewhere.
pub struct Tree {
    /// Each is followed by those within it.
    branches: Vec<Branch>,
}

impl Tree {
    /// Puts the things in the order of the tree. Of each it needs the box around it and where it counts as being.
    pub fn new<T>(things: &mut [T], span: impl Fn(&T) -> Span, place: impl Fn(&T) -> V3) -> Tree {
        let mut tree = Tree { branches: Vec::new() };
        tree.part(things, 0, &span, &place);
        tree
    }

    fn part<T>(&mut self, things: &mut [T], first: usize, span: &impl Fn(&T) -> Span, place: &impl Fn(&T) -> V3) {
        let whole = things.iter().map(span).fold(EMPTY, around);
        let at = self.branches.len();
        self.branches.push(Branch { span: whole, own: first..first + things.len(), next: at + 1 });
        if things.len() > LEAF {
            let wide = sub(whole.1, whole.0);
            let axis = (0..3).max_by(|&a, &b| wide[a].total_cmp(&wide[b])).unwrap_or(0);
            let middle = things.len() / 2;
            things.select_nth_unstable_by(middle, |a, b| place(a)[axis].total_cmp(&place(b)[axis]));
            let (one, other) = things.split_at_mut(middle);
            self.part(one, first, span, place);
            self.part(other, first + middle, span, place);
            self.branches[at].next = self.branches.len();
        }
    }

    /// The box around all that is in a branch. The first branch holds everything.
    pub fn span(&self, branch: usize) -> &Span {
        &self.branches[branch].span
    }

    pub fn within(&self, branch: usize) -> Within {
        let Branch { own, next, .. } = &self.branches[branch];
        match *next == branch + 1 {
            true => Within::Things(own.clone()),
            false => Within::Halves([branch + 1, self.branches[branch + 1].next]),
        }
    }

    /// The things in all branches without halves that this box touches.
    fn near(&self, span: Span) -> impl Iterator<Item = usize> {
        let mut at = 0;
        let leaf = move || {
            while let Some(branch) = self.branches.get(at) {
                let (now, touched) = (at, touch(&branch.span, &span));
                at = if touched { now + 1 } else { branch.next };
                if touched && branch.next == now + 1 {
                    return Some(branch.own.clone());
                }
            }
            None
        };
        std::iter::from_fn(leaf).flatten()
    }
}

/// Boxes, to find those that touch another one.
pub struct Boxes {
    /// In the order of the tree, each with its number.
    spans: Vec<(Span, usize)>,
    tree: Tree,
}

impl Boxes {
    pub fn new(spans: impl Iterator<Item = Span>) -> Boxes {
        let mut spans: Vec<(Span, usize)> = spans.enumerate().map(|(i, span)| (span, i)).collect();
        let tree = Tree::new(&mut spans, |own| own.0, |own| add(own.0.0, own.0.1));
        Boxes { spans, tree }
    }

    /// The numbers of the boxes that touch this one, in order.
    pub fn beside(&self, span: Span) -> Vec<usize> {
        let near = self.tree.near(span).map(|i| &self.spans[i]);
        let mut out: Vec<usize> = near.filter(|own| touch(&own.0, &span)).map(|own| own.1).collect();
        out.sort_unstable();
        out
    }
}
