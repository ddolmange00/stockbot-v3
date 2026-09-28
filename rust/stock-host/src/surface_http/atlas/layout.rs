//! Map coordinates, computed once per change of the members (`plan/UI.md`
//! §21): the desk draws them and computes nothing.
//!
//! Two levels, the way the legacy `/v2` map laid them out (`layout.ts`):
//!
//! 1. inside a group, instruments are circles whose radius grows with the
//!    square root of the market cap (one scale per market, the median
//!    instrument at [`MEDIAN_R`], clamped to [`NODE_R_MIN`]..[`NODE_R_MAX`]; an
//!    unknown cap is a fixed small circle, never a zero), placed largest first
//!    by front-chain circle packing (the `d3.packSiblings` algorithm, without
//!    its random enclosing step), so the large caps sit in the middle and no
//!    two circles overlap;
//! 2. the groups are circles around their members, packed the same way,
//!    largest first.
//!
//! Everything is deterministic: members arrive sorted (cap descending, then
//! code), groups sorted (radius descending, then id). Coordinates are world
//! units scaled by 100 and rounded ([`SCALE`]) so the payload carries
//! integers.

/// Published coordinates are world units × 100, rounded.
pub const SCALE: f64 = 100.0;
/// Radius of the median-cap instrument (world units).
const MEDIAN_R: f64 = 0.34;
const NODE_R_MIN: f64 = 0.16;
const NODE_R_MAX: f64 = 2.6;
/// Radius of an instrument whose cap is unknown.
const MISSING_R: f64 = 0.14;
/// Gap between two instrument circles.
const NODE_PAD: f64 = 0.07;
/// Gap between a group's outermost member and its rim.
const GROUP_INNER_PAD: f64 = 0.6;
/// Gap between two group circles.
const GROUP_PAD: f64 = 0.9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Circle {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) r: f64,
}

/// `place(b, a, c)`: puts `c` tangent to both `a` and `b`.
fn place(b: Circle, a: Circle, c: &mut Circle) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let d2 = dx * dx + dy * dy;
    if d2 > 0.0 {
        let a2 = (a.r + c.r).powi(2);
        let b2 = (b.r + c.r).powi(2);
        if a2 > b2 {
            let x = (d2 + b2 - a2) / (2.0 * d2);
            let y = (b2 / d2 - x * x).max(0.0).sqrt();
            c.x = b.x - x * dx - y * dy;
            c.y = b.y - x * dy + y * dx;
        } else {
            let x = (d2 + a2 - b2) / (2.0 * d2);
            let y = (a2 / d2 - x * x).max(0.0).sqrt();
            c.x = a.x + x * dx - y * dy;
            c.y = a.y + x * dy + y * dx;
        }
    } else {
        c.x = a.x + c.r;
        c.y = a.y;
    }
}

fn intersects(a: Circle, b: Circle) -> bool {
    let dr = a.r + b.r - 1e-6;
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    dr > 0.0 && dr * dr > dx * dx + dy * dy
}

/// Front-chain packing of circles with the given radii, in order; returns
/// centres around the origin and the radius of a circle enclosing them all.
pub(crate) fn pack(radii: &[f64]) -> (Vec<Circle>, f64) {
    let n = radii.len();
    let mut c: Vec<Circle> = radii
        .iter()
        .map(|&r| Circle { x: 0.0, y: 0.0, r })
        .collect();
    if n == 0 {
        return (c, 0.0);
    }
    if n >= 2 {
        c[0].x = -c[1].r;
        c[1].x = c[0].r;
    }
    if n >= 3 {
        let (a, b) = (c[0], c[1]);
        place(b, a, &mut c[2]);
        // The front chain, as a ring of indices.
        let mut next = vec![usize::MAX; n];
        let mut prev = vec![usize::MAX; n];
        next[0] = 1;
        prev[1] = 0;
        next[1] = 2;
        prev[2] = 1;
        next[2] = 0;
        prev[0] = 2;
        let score = |c: &[Circle], next: &[usize], node: usize| {
            let a = c[node];
            let b = c[next[node]];
            let ab = a.r + b.r;
            let dx = (a.x * b.r + b.x * a.r) / ab;
            let dy = (a.y * b.r + b.y * a.r) / ab;
            dx * dx + dy * dy
        };
        let (mut a, mut b) = (0usize, 1usize);
        let mut i = 3;
        // Each restart moves a or b along the chain; bound the work so a
        // degenerate input cannot spin (it never does on finite radii).
        let mut budget = n.saturating_mul(n).saturating_mul(4).max(64);
        'pack: while i < n {
            budget -= 1;
            if budget == 0 {
                break;
            }
            let (ca, cb) = (c[a], c[b]);
            place(ca, cb, &mut c[i]);
            let ci = c[i];
            let (mut j, mut k) = (next[b], prev[a]);
            let (mut sj, mut sk) = (c[b].r, c[a].r);
            loop {
                if sj <= sk {
                    if intersects(c[j], ci) {
                        b = j;
                        next[a] = b;
                        prev[b] = a;
                        continue 'pack;
                    }
                    sj += c[j].r;
                    j = next[j];
                } else {
                    if intersects(c[k], ci) {
                        a = k;
                        next[a] = b;
                        prev[b] = a;
                        continue 'pack;
                    }
                    sk += c[k].r;
                    k = prev[k];
                }
                if j == next[k] {
                    break;
                }
            }
            prev[i] = a;
            next[i] = b;
            next[a] = i;
            prev[b] = i;
            b = i;
            let mut best = a;
            let mut best_score = score(&c, &next, a);
            let mut node = next[i];
            while node != b {
                let s = score(&c, &next, node);
                if s < best_score {
                    best = node;
                    best_score = s;
                }
                node = next[node];
            }
            a = best;
            b = next[a];
            i += 1;
        }
        // A budget stop (never expected) leaves the rest on an outer ring.
        let mut ring = c[..i]
            .iter()
            .map(|k| k.x.hypot(k.y) + k.r)
            .fold(0.0, f64::max);
        for circle in c.iter_mut().skip(i) {
            ring += circle.r;
            circle.x = ring;
            circle.y = 0.0;
            ring += circle.r;
        }
    }
    // Recentre on the bounding box and enclose from there.
    let (min_x, max_x, min_y, max_y) = c.iter().fold(
        (f64::MAX, f64::MIN, f64::MAX, f64::MIN),
        |(a, b, cc, d), k| {
            (
                a.min(k.x - k.r),
                b.max(k.x + k.r),
                cc.min(k.y - k.r),
                d.max(k.y + k.r),
            )
        },
    );
    let (cx, cy) = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
    let mut enclose: f64 = 0.0;
    for circle in &mut c {
        circle.x -= cx;
        circle.y -= cy;
        enclose = enclose.max(circle.x.hypot(circle.y) + circle.r);
    }
    (c, enclose)
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    })
}

/// Node radii for one market's caps (one scale per market).
pub fn radii(caps: &[Option<i64>]) -> Vec<f64> {
    let mut roots: Vec<f64> = caps
        .iter()
        .flatten()
        .filter(|&&cap| cap > 0)
        .map(|&cap| (cap as f64).sqrt())
        .collect();
    let k = median(&mut roots).map_or(1.0, |m| MEDIAN_R / m);
    caps.iter()
        .map(|cap| match cap {
            Some(cap) if *cap > 0 => (k * (*cap as f64).sqrt()).clamp(NODE_R_MIN, NODE_R_MAX),
            _ => MISSING_R,
        })
        .collect()
}

/// One placed circle, in published units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// Centre x.
    pub x: i64,
    /// Centre y.
    pub y: i64,
    /// Radius.
    pub r: i64,
}

fn published(x: f64, y: f64, r: f64) -> Placed {
    Placed {
        x: (x * SCALE).round() as i64,
        y: (y * SCALE).round() as i64,
        r: (r * SCALE).round().max(1.0) as i64,
    }
}

/// A market's layout: one [`Placed`] per group and per node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Per group, in the input group order.
    pub groups: Vec<Placed>,
    /// Per node, in the input node order.
    pub nodes: Vec<Placed>,
    /// `[min_x, min_y, max_x, max_y]`.
    pub bounds: [i64; 4],
}

/// Lays out `members[g]` (node indices, already sorted largest first) of each
/// group `g`, with `node_r` the node radii.
pub fn layout(members: &[Vec<usize>], node_r: &[f64]) -> Layout {
    let mut local: Vec<Vec<Circle>> = Vec::with_capacity(members.len());
    let mut group_r = Vec::with_capacity(members.len());
    for list in members {
        let radii: Vec<f64> = list.iter().map(|&i| node_r[i] + NODE_PAD).collect();
        let (circles, enclose) = pack(&radii);
        local.push(circles);
        group_r.push(enclose + GROUP_INNER_PAD);
    }
    // Groups: largest first, ties by input order (the caller's id order).
    let mut order: Vec<usize> = (0..members.len()).collect();
    order.sort_by(|&a, &b| group_r[b].total_cmp(&group_r[a]).then(a.cmp(&b)));
    let padded: Vec<f64> = order.iter().map(|&g| group_r[g] + GROUP_PAD).collect();
    let (centres, _) = pack(&padded);
    let mut groups = vec![published(0.0, 0.0, 0.0); members.len()];
    let mut nodes = vec![published(0.0, 0.0, 0.0); node_r.len()];
    let mut bounds = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    for (slot, &g) in order.iter().enumerate() {
        let centre = centres[slot];
        let placed = published(centre.x, centre.y, group_r[g]);
        bounds[0] = bounds[0].min(placed.x - placed.r);
        bounds[1] = bounds[1].min(placed.y - placed.r);
        bounds[2] = bounds[2].max(placed.x + placed.r);
        bounds[3] = bounds[3].max(placed.y + placed.r);
        groups[g] = placed;
        for (k, &i) in members[g].iter().enumerate() {
            let circle = local[g][k];
            nodes[i] = published(centre.x + circle.x, centre.y + circle.y, node_r[i]);
        }
    }
    if members.is_empty() {
        bounds = [0, 0, 1, 1];
    }
    Layout {
        groups,
        nodes,
        bounds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The contract the desk relies on: no two instrument circles of a group
    /// overlap, and every member lies inside its group circle.
    #[test]
    fn packed_members_do_not_overlap_and_stay_inside_their_group() {
        let caps: Vec<Option<i64>> = (0..400)
            .map(|i| (i % 7 != 0).then_some(((i * 7919) % 100_000 + 50) as i64))
            .collect();
        let r = radii(&caps);
        let members = vec![(0..250).collect::<Vec<_>>(), (250..400).collect()];
        let out = layout(&members, &r);
        for (g, list) in members.iter().enumerate() {
            let group = out.groups[g];
            for (a, &i) in list.iter().enumerate() {
                let p = out.nodes[i];
                let inside = ((p.x - group.x) as f64).hypot((p.y - group.y) as f64) + p.r as f64;
                assert!(inside <= group.r as f64 + 2.0, "node {i} leaves group {g}");
                for &j in &list[a + 1..] {
                    let q = out.nodes[j];
                    let d = ((p.x - q.x) as f64).hypot((p.y - q.y) as f64);
                    assert!(d + 2.0 >= (p.r + q.r) as f64, "{i} overlaps {j}");
                }
            }
        }
        let (a, b) = (out.groups[0], out.groups[1]);
        let d = ((a.x - b.x) as f64).hypot((a.y - b.y) as f64);
        assert!(d + 2.0 >= (a.r + b.r) as f64, "groups overlap");
        assert_eq!(layout(&members, &r), out, "deterministic");
    }
}
