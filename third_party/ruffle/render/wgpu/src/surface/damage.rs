//! OpenHero patch: how two lists of drawing commands are compared, and which
//! rectangles of the stage are drawn again.
//!
//! `changed_bounds` in `backend.rs` finds what differs with `common_runs`. The
//! rectangles it finds are then joined into a few with `DrawnParts::covering`.

use ruffle_render::commands::Command;
use std::fmt::{Debug, Formatter};

/// A rectangle `[x, y, w, h]` in physical pixels.
type Rect = [u32; 4];

/// The most rectangles one frame draws separately.
pub const MAX_PARTS: usize = 4;

/// What drawing one more rectangle costs besides its pixels, given as a number
/// of pixels. Each one goes through the whole command list and has render
/// passes of its own. The number is an estimate and was not measured.
const COST_OF_A_PART: i64 = 128 * 1024;

/// How many rectangles are kept apart while more of them are still coming in.
const MAX_HELD: usize = 16;

/// The rectangles that a frame drew. There are 1 to `MAX_PARTS` of them. They
/// may overlap, and a pixel in two of them is then drawn twice.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DrawnParts {
    /// The entries from `count` on are always zero.
    rects: [Rect; MAX_PARTS],
    count: usize,
}

impl DrawnParts {
    pub fn one(rect: Rect) -> Self {
        let mut rects = [[0; 4]; MAX_PARTS];
        rects[0] = rect;
        Self { rects, count: 1 }
    }

    /// Joins `rects` into a few rectangles that together hold all of them. Two
    /// are joined when that costs less than drawing both, or when there are too
    /// many. The answer is `None` when `rects` is empty.
    pub fn covering(rects: impl IntoIterator<Item = Rect>) -> Option<Self> {
        let mut parts: Vec<Rect> = Vec::new();
        for rect in rects {
            if parts.iter().any(|part| joined(*part, rect) == *part) {
                continue;
            }
            parts.retain(|part| joined(*part, rect) != rect);
            parts.push(rect);
            if parts.len() > MAX_HELD {
                join_two(&mut parts, true);
            }
        }
        loop {
            let too_many = parts.len() > MAX_PARTS;
            if !join_two(&mut parts, too_many) {
                break;
            }
        }

        // Three or four rectangles may be dearer than all of them joined, even
        // when no two of them are.
        let all = parts.iter().copied().reduce(joined)?;
        let apart: i64 = parts.iter().map(|part| area(*part) + COST_OF_A_PART).sum();
        if area(all) + COST_OF_A_PART <= apart {
            return Some(Self::one(all));
        }
        parts.sort_by_key(|[x, y, ..]| (*y, *x));
        let mut rects = [[0; 4]; MAX_PARTS];
        rects[..parts.len()].copy_from_slice(&parts);
        Some(Self {
            rects,
            count: parts.len(),
        })
    }

    pub fn as_slice(&self) -> &[Rect] {
        &self.rects[..self.count]
    }

    /// The smallest rectangle that holds all of them.
    pub fn bounds(&self) -> Rect {
        self.as_slice()
            .iter()
            .copied()
            .reduce(joined)
            .unwrap_or_default()
    }

    /// How many pixels are drawn. A pixel in two rectangles counts twice.
    pub fn pixels(&self) -> u64 {
        self.as_slice()
            .iter()
            .map(|[_, _, w, h]| u64::from(*w) * u64::from(*h))
            .sum()
    }
}

impl Debug for DrawnParts {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

fn area([_, _, w, h]: Rect) -> i64 {
    i64::from(w) * i64::from(h)
}

fn joined(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    let right = (a[0] + a[2]).max(b[0] + b[2]);
    let below = (a[1] + a[3]).max(b[1] + b[3]);
    [x, y, right - x, below - y]
}

/// Joins the two rectangles that are the cheapest to join. Without `always` it
/// does so only when one draw of both costs no more than two draws. Answers
/// whether it joined any.
fn join_two(parts: &mut Vec<Rect>, always: bool) -> bool {
    let mut best: Option<(i64, usize, usize)> = None;
    for j in 1..parts.len() {
        for i in 0..j {
            let extra = area(joined(parts[i], parts[j])) - area(parts[i]) - area(parts[j]);
            if best.is_none_or(|(least, ..)| extra < least) {
                best = Some((extra, i, j));
            }
        }
    }
    match best {
        Some((extra, i, j)) if always || extra <= COST_OF_A_PART => {
            // `i` is smaller than `j`, so it stays where it is.
            let other = parts.swap_remove(j);
            parts[i] = joined(parts[i], other);
            true
        }
        _ => false,
    }
}

/// `len` commands that draw the same in two lists. They begin at `a` in the
/// first list and at `b` in the second one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub a: usize,
    pub b: usize,
    pub len: usize,
}

/// How many commands in a row have to be alike before the lists count as
/// aligned again.
const ALIKE_IN_A_ROW: usize = 3;

/// The most commands that may have been added and removed at one place. When
/// there were more, the lists are only aligned at equal distances from it.
const MAX_SHIFT: usize = 64;

/// The most comparisons that are spent on the commands between the common
/// beginning and the common end. The rest counts as changed after that.
const MAX_COMPARISONS: usize = 50_000;

/// Finds commands that stand in both lists in the same order. The last run
/// always ends at the end of both lists, and it may be empty. Every command
/// outside the runs was added, removed, moved or changed.
///
/// The runs need not be the longest possible ones. Fewer or other runs only
/// make more commands count as changed.
pub fn common_runs(a: &[Command], b: &[Command]) -> Vec<Run> {
    let begin = alike_at_the_start(a, b);
    let end = a[begin..]
        .iter()
        .rev()
        .zip(b[begin..].iter().rev())
        .take_while(|(a, b)| a.draws_the_same(b))
        .count();
    let (a_end, b_end) = (a.len() - end, b.len() - end);

    let mut runs = vec![Run {
        a: 0,
        b: 0,
        len: begin,
    }];
    let (mut i, mut j) = (begin, begin);
    let mut comparisons = MAX_COMPARISONS;
    while let Some((skip_a, skip_b)) = next_alike(&a[i..a_end], &b[j..b_end], &mut comparisons) {
        i += skip_a;
        j += skip_b;
        let len = alike_at_the_start(&a[i..a_end], &b[j..b_end]);
        runs.push(Run { a: i, b: j, len });
        i += len;
        j += len;
    }
    runs.push(Run {
        a: a_end,
        b: b_end,
        len: end,
    });
    runs
}

fn alike_at_the_start(a: &[Command], b: &[Command]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(a, b)| a.draws_the_same(b))
        .count()
}

/// How many commands to skip in each list until they are alike again. The first
/// commands of the two lists differ. The answer is `None` when no such place is
/// found, or when `comparisons` runs out.
fn next_alike(a: &[Command], b: &[Command], comparisons: &mut usize) -> Option<(usize, usize)> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    // Whether `wanted` commands in a row are alike, or fewer when one of the
    // lists ends before that.
    let mut alike = |i: usize, j: usize, wanted: usize| {
        for k in 0..wanted {
            let (Some(a), Some(b)) = (a.get(i + k), b.get(j + k)) else {
                return k > 0;
            };
            if *comparisons == 0 {
                return false;
            }
            *comparisons -= 1;
            if !a.draws_the_same(b) {
                return false;
            }
        }
        true
    };

    // Most changes put another command in the place of an old one. One equal
    // drawing command at the same distance is then enough. Mask commands all
    // look the same, so a single one of them proves nothing.
    let straight = (1..a.len().min(b.len())).find(|&d| {
        let is_mask = matches!(
            a[d],
            Command::PushMask | Command::ActivateMask | Command::DeactivateMask | Command::PopMask
        );
        alike(d, d, if is_mask { ALIKE_IN_A_ROW } else { 1 })
    });

    // Commands that were added or removed shift the rest of the list.
    let end = straight.map_or(MAX_SHIFT + 1, |d| (2 * d).min(MAX_SHIFT + 1));
    for shift in 1..end {
        for i in 0..=shift {
            let j = shift - i;
            if i != j && alike(i, j, ALIKE_IN_A_ROW) {
                return Some((i, j));
            }
        }
    }
    straight.map(|d| (d, d))
}
