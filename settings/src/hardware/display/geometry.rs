//! Positions in Mutter layout units. Canvas zoom is independent of output scale.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    fn overlaps(self, other: Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    fn touches(self, other: Self) -> bool {
        let dx = self.right().min(other.right()) - self.x.max(other.x);
        let dy = self.bottom().min(other.bottom()) - self.y.max(other.y);
        (dx == 0 && dy > 0) || (dy == 0 && dx > 0)
    }

    fn distance(self, other: Self) -> i64 {
        (i64::from(self.x) - i64::from(other.x)).pow(2)
            + (i64::from(self.y) - i64::from(other.y)).pow(2)
    }
}

pub(super) fn valid(rects: &[Rect]) -> bool {
    if rects.is_empty()
        || rects.iter().enumerate().any(|(i, r)| {
            r.w <= 0
                || r.h <= 0
                || r.x < 0
                || r.y < 0
                || rects[..i].iter().any(|&other| r.overlaps(other))
        })
    {
        return false;
    }
    connected(rects)
}

fn connected(rects: &[Rect]) -> bool {
    let mut connected = vec![false; rects.len()];
    let mut stack = vec![0];
    connected[0] = true;
    while let Some(i) = stack.pop() {
        for (j, r) in rects.iter().enumerate() {
            if !connected[j] && r.touches(rects[i]) {
                connected[j] = true;
                stack.push(j);
            }
        }
    }
    connected.into_iter().all(|v| v)
}

// Keep some shared edge for pointer travel, and provide magnetic alignment
// at the two ends and middle without quantizing arbitrary offsets.
fn align(pos: i32, size: i32, start: i32, length: i32, snap: i32) -> i32 {
    let end = start + length - size;
    let nearest = [start, end, (start + end) / 2]
        .into_iter()
        .min_by_key(|v| v.abs_diff(pos))
        .unwrap();
    if nearest.abs_diff(pos) <= snap as u32 {
        return nearest;
    }
    let shared = 16.min(size).min(length);
    pos.clamp(start - size + shared, start + length - shared)
}

fn attach(target: Rect, fixed: &[Rect], snap: i32) -> Rect {
    fixed
        .iter()
        .flat_map(|r| {
            let x = align(target.x, target.w, r.x, r.w, snap);
            let y = align(target.y, target.h, r.y, r.h, snap);
            [
                Rect {
                    x: r.x - target.w,
                    y,
                    ..target
                },
                Rect {
                    x: r.right(),
                    y,
                    ..target
                },
                Rect {
                    x,
                    y: r.y - target.h,
                    ..target
                },
                Rect {
                    x,
                    y: r.bottom(),
                    ..target
                },
            ]
        })
        .filter(|candidate| !fixed.iter().any(|&r| r.overlaps(*candidate)))
        .min_by_key(|candidate| candidate.distance(target))
        // At least the outermost edges are always free.
        .unwrap()
}

// Build out from the anchor, retaining every still-valid coordinate before
// closing gaps. Removing a bridge display may leave several components.
pub(super) fn reflow(rects: &mut [Rect], anchor: usize, moving: Option<usize>) {
    let mut fixed = vec![rects[anchor]];
    let mut pending: Vec<_> = (0..rects.len())
        .filter(|&i| i != anchor && Some(i) != moving)
        .collect();
    while !pending.is_empty() {
        let (index, placed) = pending
            .iter()
            .map(|&i| {
                let r = rects[i];
                let placed = if fixed.iter().any(|&f| r.touches(f))
                    && !fixed.iter().any(|&f| r.overlaps(f))
                {
                    r
                } else {
                    attach(r, &fixed, 0)
                };
                (i, placed)
            })
            .min_by_key(|&(i, placed)| placed.distance(rects[i]))
            .unwrap();
        fixed.push(placed);
        rects[index] = placed;
        pending.retain(|&i| i != index);
    }
}

pub(super) fn place(rects: &mut [Rect], index: usize, x: i32, y: i32, snap: i32) {
    if rects.len() < 2 {
        return;
    }
    let target = Rect {
        x,
        y,
        ..rects[index]
    };
    // A center-to-center drag should swap two displays without requiring
    // the pointer to travel beyond the edge of the canvas.
    if rects.len() == 2 {
        let other = rects[1 - index];
        let old = rects[index];
        let cx = x + target.w / 2;
        let cy = y + target.h / 2;
        if (cx - other.x - other.w / 2).abs() <= other.w / 4
            && (cy - other.y - other.h / 2).abs() <= other.h / 4
        {
            let r = &mut rects[index];
            if old.right() == other.x {
                r.x = other.right();
            } else if old.x == other.right() {
                r.x = other.x - r.w;
            } else if old.bottom() == other.y {
                r.y = other.bottom();
            } else {
                r.y = other.y - r.h;
            }
            return;
        }
    }
    let mut fixed = rects.to_vec();
    fixed.remove(index);
    rects[index] = attach(target, &fixed, snap);
    if !connected(rects) {
        let anchor = usize::from(index == 0);
        reflow(rects, anchor, Some(index));
        let mut fixed = rects.to_vec();
        fixed.remove(index);
        rects[index] = attach(target, &fixed, snap);
    }
}
