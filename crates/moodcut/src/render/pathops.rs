//! After Effects' shape layer path operators, applied to a shape's geometry
//! in this order: Round Corners, Pucker & Bloat, Twist, Zig Zag, Wiggle
//! Paths. (Offset Paths is drawn as a fill-colored stroke by `shapes`.)

use super::eval::Ev;
use crate::model::project::Props;
use resvg::tiny_skia::{Path, PathBuilder, PathSegment};

type P2 = (f32, f32);

/// A subpath as cubic segments (p0, c1, c2, p1) and whether it closes.
struct Sub {
    segs: Vec<[P2; 4]>,
    closed: bool,
}

fn lerp(a: P2, b: P2, t: f32) -> P2 {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn dist(a: P2, b: P2) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn subs_of(path: &Path) -> Vec<Sub> {
    let mut out: Vec<Sub> = vec![];
    let mut cur: Vec<[P2; 4]> = vec![];
    let (mut last, mut start) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                if !cur.is_empty() {
                    out.push(Sub { segs: std::mem::take(&mut cur), closed: false });
                }
                last = (p.x, p.y);
                start = last;
            }
            PathSegment::LineTo(p) => {
                let q = (p.x, p.y);
                cur.push([last, lerp(last, q, 1.0 / 3.0), lerp(last, q, 2.0 / 3.0), q]);
                last = q;
            }
            PathSegment::QuadTo(c, p) => {
                let (c, q) = ((c.x, c.y), (p.x, p.y));
                cur.push([last, lerp(last, c, 2.0 / 3.0), lerp(q, c, 2.0 / 3.0), q]);
                last = q;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let q = (p.x, p.y);
                cur.push([last, (c1.x, c1.y), (c2.x, c2.y), q]);
                last = q;
            }
            PathSegment::Close => {
                if dist(last, start) > 1e-3 {
                    cur.push([last, lerp(last, start, 1.0 / 3.0), lerp(last, start, 2.0 / 3.0), start]);
                }
                if !cur.is_empty() {
                    out.push(Sub { segs: std::mem::take(&mut cur), closed: true });
                }
                last = start;
            }
        }
    }
    if !cur.is_empty() {
        out.push(Sub { segs: cur, closed: false });
    }
    out
}

fn path_of(subs: &[Sub]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for s in subs {
        let Some(first) = s.segs.first() else { continue };
        pb.move_to(first[0].0, first[0].1);
        for c in &s.segs {
            pb.cubic_to(c[1].0, c[1].1, c[2].0, c[2].1, c[3].0, c[3].1);
        }
        if s.closed {
            pb.close();
        }
    }
    pb.finish()
}

fn is_straight(c: &[P2; 4]) -> bool {
    dist(c[1], lerp(c[0], c[3], 1.0 / 3.0)) < 0.05 && dist(c[2], lerp(c[0], c[3], 2.0 / 3.0)) < 0.05
}

fn line_seg(a: P2, b: P2) -> [P2; 4] {
    [a, lerp(a, b, 1.0 / 3.0), lerp(a, b, 2.0 / 3.0), b]
}

/// Round Corners: each corner between two straight segments becomes an arc.
fn round_corners(s: &Sub, r: f32) -> Sub {
    let n = s.segs.len();
    if n < 2 {
        return Sub { segs: s.segs.clone(), closed: s.closed };
    }
    // straight segments shortened at both ends, and the arcs that join them
    let corner = |i: usize| -> bool {
        // corner at the end of segment i (start of i+1)
        (s.closed || i + 1 < n) && is_straight(&s.segs[i]) && is_straight(&s.segs[(i + 1) % n])
    };
    let cut = |i: usize| -> f32 { r.min(dist(s.segs[i][0], s.segs[i][3]) / 2.0) };
    let mut out: Vec<[P2; 4]> = vec![];
    for i in 0..n {
        let c = s.segs[i];
        if !is_straight(&c) {
            out.push(c);
            continue;
        }
        let len = dist(c[0], c[3]).max(1e-6);
        let prev = if i == 0 { if s.closed { Some(n - 1) } else { None } } else { Some(i - 1) };
        let a = match prev {
            Some(p) if corner(p) => lerp(c[0], c[3], cut(i).min(cut(p)) / len),
            _ => c[0],
        };
        let b = if corner(i) { lerp(c[3], c[0], cut(i).min(cut((i + 1) % n)) / len) } else { c[3] };
        out.push(line_seg(a, b));
        if corner(i) {
            let nx = s.segs[(i + 1) % n];
            let nlen = dist(nx[0], nx[3]).max(1e-6);
            let b2 = lerp(nx[0], nx[3], cut((i + 1) % n).min(cut(i)) / nlen);
            let v = c[3];
            let k = 0.5523;
            out.push([b, lerp(b, v, k), lerp(b2, v, k), b2]);
        }
    }
    // a closed path starts at the trimmed start of its first segment
    Sub { segs: out, closed: s.closed }
}

fn polyline(s: &Sub) -> Vec<P2> {
    let mut pts = vec![];
    if let Some(f) = s.segs.first() {
        pts.push(f[0]);
    }
    for c in &s.segs {
        let n = if is_straight(c) { 1 } else { 12 };
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            pts.push((
                u * u * u * c[0].0 + 3.0 * u * u * t * c[1].0 + 3.0 * u * t * t * c[2].0 + t * t * t * c[3].0,
                u * u * u * c[0].1 + 3.0 * u * u * t * c[1].1 + 3.0 * u * t * t * c[2].1 + t * t * t * c[3].1,
            ));
        }
    }
    pts
}

/// Points spaced `step` apart along a polyline (the last kept).
fn resample(pts: &[P2], step: f32) -> Vec<P2> {
    let mut out = vec![];
    if pts.is_empty() {
        return out;
    }
    out.push(pts[0]);
    let mut carry = 0.0;
    for w in pts.windows(2) {
        let l = dist(w[0], w[1]);
        let mut s = step - carry;
        while s <= l {
            out.push(lerp(w[0], w[1], s / l.max(1e-6)));
            s += step;
        }
        carry = (carry + l) % step;
    }
    if let Some(&last) = pts.last() {
        if out.last().is_none_or(|p| dist(*p, last) > 1e-3) {
            out.push(last);
        }
    }
    out
}

fn normal_at(pts: &[P2], i: usize, closed: bool) -> P2 {
    let n = pts.len();
    if n < 2 {
        return (0.0, 0.0);
    }
    let a = if i == 0 { if closed { pts[n - 2] } else { pts[0] } } else { pts[i - 1] };
    let b = if i + 1 >= n { if closed { pts[1] } else { pts[n - 1] } } else { pts[i + 1] };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    (-dy / l, dx / l)
}

/// Smooth 1D noise in -1..1.
fn noise(x: f32, seed: f32) -> f32 {
    let h = |i: f32| ((i * 127.1 + seed * 311.7).sin() * 43758.547).fract() * 2.0 - 1.0;
    let i = x.floor();
    let f = x - i;
    let u = f * f * (3.0 - 2.0 * f);
    h(i) * (1.0 - u) + h(i + 1.0) * u
}

/// True when a shape has a path operator to run.
pub fn active(ev: &Ev, p: &Props) -> bool {
    ["roundCorners", "pucker", "twist", "zigzag", "wiggle"].iter().any(|k| ev.f(p, k).abs() > 1e-4)
}

/// Runs the path operators on `path` (shape-local coordinates).
pub fn apply(path: Path, ev: &Ev, p: &Props) -> Option<Path> {
    if !active(ev, p) {
        return Some(path);
    }
    let mut subs = subs_of(&path);
    let rc = ev.f(p, "roundCorners");
    if rc > 0.0 {
        subs = subs.iter().map(|s| round_corners(s, rc)).collect();
    }
    let verts: Vec<P2> = subs.iter().flat_map(|s| s.segs.iter().map(|c| c[0])).collect();
    let n = verts.len().max(1) as f32;
    let center = verts.iter().fold((0.0, 0.0), |a, v| (a.0 + v.0 / n, a.1 + v.1 / n));
    let pk = ev.f(p, "pucker") / 100.0;
    if pk.abs() > 1e-4 {
        let mv = |q: P2, k: f32| (center.0 + (q.0 - center.0) * k, center.1 + (q.1 - center.1) * k);
        for s in subs.iter_mut() {
            for c in s.segs.iter_mut() {
                *c = [mv(c[0], 1.0 - pk), mv(c[1], 1.0 + pk), mv(c[2], 1.0 + pk), mv(c[3], 1.0 - pk)];
            }
        }
    }
    let (tw, zz, wg) = (ev.f(p, "twist"), ev.f(p, "zigzag"), ev.f(p, "wiggle"));
    if tw.abs() < 1e-4 && zz <= 0.0 && wg <= 0.0 {
        return path_of(&subs).or(Some(path));
    }
    // the rest work on points along the path
    let mut polys: Vec<(Vec<P2>, bool)> = subs.iter().map(|s| (polyline(s), s.closed)).collect();
    if tw.abs() > 1e-4 {
        let maxd = polys.iter().flat_map(|(v, _)| v.iter()).map(|q| dist(*q, center)).fold(1e-3, f32::max);
        for (pts, _) in polys.iter_mut() {
            for q in pts.iter_mut() {
                let d = dist(*q, center);
                let (sn, cs) = (tw * d / maxd).to_radians().sin_cos();
                let (x, y) = (q.0 - center.0, q.1 - center.1);
                *q = (center.0 + x * cs - y * sn, center.1 + x * sn + y * cs);
            }
        }
    }
    if zz > 0.0 {
        let ridges = ev.f(p, "ridges").clamp(1.0, 1000.0);
        let smooth = ev.bool(p, "zigzagSmooth");
        for (pts, closed) in polys.iter_mut() {
            let total: f32 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
            if total <= 0.0 {
                continue;
            }
            let fine = resample(pts, (total / (ridges * if smooth { 8.0 } else { 2.0 })).max(0.5));
            let m = fine.len();
            let shifted: Vec<P2> = (0..m)
                .map(|i| {
                    let nrm = normal_at(&fine, i, *closed);
                    let k = if smooth { (i as f32 / 8.0 * std::f32::consts::PI * 2.0).sin() } else if i % 2 == 0 { 1.0 } else { -1.0 };
                    (fine[i].0 + nrm.0 * zz * k, fine[i].1 + nrm.1 * zz * k)
                })
                .collect();
            *pts = shifted;
        }
    }
    if wg > 0.0 {
        let detail = ev.f(p, "wiggleDetail").clamp(0.1, 100.0);
        let speed = ev.f(p, "wiggleSpeed");
        let tt = ev.t as f32 * speed;
        for (k, (pts, closed)) in polys.iter_mut().enumerate() {
            let fine = resample(pts, (100.0 / detail / 4.0).max(0.5));
            let mut s_acc = 0.0f32;
            let mut out = Vec::with_capacity(fine.len());
            for i in 0..fine.len() {
                if i > 0 {
                    s_acc += dist(fine[i - 1], fine[i]);
                }
                let nrm = normal_at(&fine, i, *closed);
                let x = s_acc * detail / 100.0;
                let d = noise(x + tt, k as f32 + 1.0) * 0.7 + noise(x * 2.3 - tt * 1.3, k as f32 + 7.0) * 0.3;
                out.push((fine[i].0 + nrm.0 * wg * d, fine[i].1 + nrm.1 * wg * d));
            }
            if *closed && out.len() > 2 {
                let first = out[0];
                if let Some(l) = out.last_mut() {
                    *l = first;
                }
            }
            *pts = out;
        }
    }
    let mut pb = PathBuilder::new();
    for (pts, closed) in &polys {
        if pts.len() < 2 {
            continue;
        }
        pb.move_to(pts[0].0, pts[0].1);
        for q in &pts[1..] {
            pb.line_to(q.0, q.1);
        }
        if *closed {
            pb.close();
        }
    }
    pb.finish().or(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::tiny_skia::Rect;

    #[test]
    fn subpaths_round_trip_a_rectangle() {
        let p = PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 100.0, 50.0).unwrap());
        let subs = subs_of(&p);
        assert_eq!(subs.len(), 1);
        assert!(subs[0].closed);
        assert_eq!(subs[0].segs.len(), 4);
        let r = round_corners(&subs[0], 10.0);
        assert_eq!(r.segs.len(), 8, "four sides and four arcs");
        let b = path_of(std::slice::from_ref(&r)).unwrap().bounds();
        assert!((b.width() - 100.0).abs() < 0.5 && (b.height() - 50.0).abs() < 0.5);
    }
}

/// Arc-length table of a path (its subpaths one after another), for placing
/// things along it (text on a path).
pub struct ArcTable {
    pts: Vec<P2>,
    cum: Vec<f32>,
}

impl ArcTable {
    pub fn new(path: &Path) -> ArcTable {
        let mut pts: Vec<P2> = vec![];
        for s in subs_of(path) {
            for q in polyline(&s) {
                if pts.last().is_none_or(|l| dist(*l, q) > 1e-4) {
                    pts.push(q);
                }
            }
        }
        let mut cum = vec![0.0f32; pts.len()];
        for i in 1..pts.len() {
            cum[i] = cum[i - 1] + dist(pts[i - 1], pts[i]);
        }
        ArcTable { pts, cum }
    }

    pub fn len(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.pts.len() < 2
    }

    /// The point at distance `s` along the path and the path's direction there
    /// (radians); beyond either end it continues straight.
    pub fn at(&self, s: f32) -> (P2, f32) {
        if self.pts.len() < 2 {
            return (self.pts.first().copied().unwrap_or((0.0, 0.0)), 0.0);
        }
        let n = self.pts.len();
        let i = match self.cum.binary_search_by(|c| c.total_cmp(&s)) {
            Ok(i) => i.clamp(1, n - 1),
            Err(i) => i.clamp(1, n - 1),
        };
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let seg = (self.cum[i] - self.cum[i - 1]).max(1e-6);
        let t = (s - self.cum[i - 1]) / seg;
        let ang = (b.1 - a.1).atan2(b.0 - a.0);
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), ang)
    }
}
