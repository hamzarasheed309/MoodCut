//! Warp Stabilizer (After Effects' Warp Stabilizer VFX). The `stabilize`
//! analysis measures the camera's motion from one frame to the next (features
//! tracked over the whole picture, fitted with RANSAC so people and cars
//! moving through the shot don't count) and stores it in the project
//! (`Project::stabs`). Here that shaky camera path is smoothed, or locked to
//! one frame (No Motion), and every frame is warped from the measured path to
//! the smooth one: position only, position + scale + rotation, or full
//! perspective. Framing then deals with the moving edges: crop them away,
//! scale up just enough to hide them (Stabilize, Crop, Auto-scale), or fill
//! them with a blurred copy of the frame.
//!
//! Coordinates are isotropic fractions of the frame width (x 0..1, y 0..h/w),
//! so one analysis serves every decode size and proxies.

use super::linalg::{inv, mul, M3};
use super::pixel;
use super::planar;
use crate::model::project::Stab;
use parking_lot::Mutex;
use rayon::prelude::*;
use resvg::tiny_skia::Pixmap;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

const I3: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Position only.
    Position,
    /// Position, scale and rotation.
    Similarity,
    /// Perspective (a homography per frame).
    Perspective,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Stabilize only: the moving edges show.
    Stabilize,
    /// Crop to the area every frame covers (no scaling).
    Crop,
    /// Scale up just enough to hide the edges (up to `maxscale`).
    AutoScale,
    /// Fill the edges with a blurred copy of the frame.
    Fill,
}

/// The user's settings (the `warpstab` effect's parameters).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// Smoothness in percent (50 = a gaussian of one second).
    pub smooth: f64,
    pub method: Method,
    /// Lock the camera to one frame instead of smoothing it.
    pub nomotion: bool,
    pub framing: Framing,
    /// Largest auto-scale, percent.
    pub maxscale: f64,
    /// Extra scale on top, percent.
    pub scale: f64,
}

impl Params {
    pub fn parse(smooth: f64, method: &str, result: &str, framing: &str, maxscale: f64, scale: f64) -> Params {
        Params {
            smooth: smooth.clamp(0.0, 1000.0),
            method: match method {
                "position" | "pos" => Method::Position,
                "perspective" | "persp" => Method::Perspective,
                _ => Method::Similarity,
            },
            nomotion: matches!(result, "nomotion" | "none" | "lock" | "locked"),
            framing: match framing {
                "stabilize" | "none" | "stabilizeonly" => Framing::Stabilize,
                "crop" => Framing::Crop,
                "fill" | "synth" | "synthesize" | "edges" => Framing::Fill,
                _ => Framing::AutoScale,
            },
            maxscale: maxscale.clamp(100.0, 800.0),
            scale: scale.clamp(10.0, 800.0),
        }
    }
}

/// Per-frame corrections of an analysis under one set of params.
pub struct Corr {
    pub t0: f64,
    pub fps: f64,
    /// height / width of the analyzed frame.
    pub aspect: f64,
    /// Display -> source mapping per frame (isotropic fractions), zoom included.
    pub inv: Vec<M3>,
    /// The scale needed to hide every edge (1 = none needed).
    pub needed: f64,
    /// The scale applied (auto-scale capped by maxscale, times the extra scale).
    pub zoom: f64,
    /// Crop framing: the visible part of the display, as a fraction of the frame about its center.
    pub crop: Option<f64>,
    pub fill: bool,
    /// Analyzed frames whose motion couldn't be measured well (index ranges).
    pub weak: Vec<(usize, usize)>,
}

impl Corr {
    /// The display -> source mapping at a source time (seconds).
    pub fn at(&self, src_t: f64) -> M3 {
        if self.inv.is_empty() {
            return I3;
        }
        let k = ((src_t - self.t0) * self.fps).round();
        let k = (k.max(0.0) as usize).min(self.inv.len() - 1);
        self.inv[k]
    }
}

fn apply(h: &M3, x: f64, y: f64) -> (f64, f64) {
    planar::apply(h, x, y)
}

fn translate(dx: f64, dy: f64) -> M3 {
    [[1.0, 0.0, dx], [0.0, 1.0, dy], [0.0, 0.0, 1.0]]
}

/// Scale `z` about (cx, cy).
fn zoom_about(z: f64, cx: f64, cy: f64) -> M3 {
    [[z, 0.0, cx - z * cx], [0.0, z, cy - z * cy], [0.0, 0.0, 1.0]]
}

fn normalized(m: M3) -> M3 {
    let k = m[2][2];
    if k.abs() < 1e-12 {
        return m;
    }
    m.map(|r| r.map(|v| v / k))
}

/// Gaussian smoothing of a series (sigma in samples), weights renormalized at the ends.
pub fn gauss(v: &[f64], sigma: f64) -> Vec<f64> {
    if sigma < 0.3 || v.len() < 3 {
        return v.to_vec();
    }
    let r = (sigma * 3.0).ceil() as isize;
    let w: Vec<f64> = (-r..=r).map(|i| (-(i as f64).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let n = v.len() as isize;
    (0..n)
        .map(|i| {
            let (mut s, mut ws) = (0.0, 0.0);
            for (j, wk) in (-r..=r).zip(&w) {
                let k = i + j;
                if k >= 0 && k < n {
                    s += v[k as usize] * wk;
                    ws += wk;
                }
            }
            s / ws.max(1e-12)
        })
        .collect()
}

/// The smallest scale about the center at which the display frame, mapped back
/// through `h_inv` (display -> source), stays inside the source frame.
fn needed_zoom(h_inv: &M3, aspect: f64) -> f64 {
    let (cx, cy) = (0.5, aspect / 2.0);
    let inside = |z: f64| {
        [(0.0, 0.0), (1.0, 0.0), (1.0, aspect), (0.0, aspect)].iter().all(|&(x, y)| {
            let (u, v) = (cx + (x - cx) / z, cy + (y - cy) / z);
            let (s, t) = apply(h_inv, u, v);
            s >= -1e-6 && s <= 1.0 + 1e-6 && t >= -1e-6 && t <= aspect + 1e-6
        })
    };
    if inside(1.0) {
        return 1.0;
    }
    let (mut lo, mut hi) = (1.0, 8.0);
    if !inside(hi) {
        return hi;
    }
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if inside(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Index ranges where fewer than 30% of the features agreed on the motion.
fn weak_ranges(conf: &[f32]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut start = None;
    for (i, c) in conf.iter().enumerate() {
        let bad = *c < 0.3;
        match (bad, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, conf.len().saturating_sub(1)));
    }
    out
}

/// Computes the corrections (no caching; see `corrections`).
pub fn compute(s: &Stab, prm: &Params) -> Corr {
    let n = s.sim.len() + 1;
    let aspect = if s.w > 0 { s.h as f64 / s.w as f64 } else { 9.0 / 16.0 };
    let (cx, cy) = (0.5, aspect / 2.0);
    let sigma = prm.smooth * 0.02 * s.fps.max(1.0);
    let reference = n / 2;
    // forward correction per frame: current frame -> smoothed (display) frame
    let fwd: Vec<M3> = match prm.method {
        Method::Position | Method::Similarity => {
            let (mut px, mut py, mut th, mut sg) = (vec![cx], vec![cy], vec![0.0], vec![0.0]);
            for m in &s.sim {
                let sm: M3 = [[m[0] as f64, -(m[1] as f64), m[2] as f64], [m[1] as f64, m[0] as f64, m[3] as f64], [0.0, 0.0, 1.0]];
                let (x, y) = apply(&sm, *px.last().unwrap(), *py.last().unwrap());
                px.push(x);
                py.push(y);
                th.push(th.last().unwrap() + (m[1] as f64).atan2(m[0] as f64));
                sg.push(sg.last().unwrap() + ((m[0] as f64).hypot(m[1] as f64)).max(1e-6).ln());
            }
            let target = |v: &Vec<f64>| -> Vec<f64> { if prm.nomotion { vec![v[reference]; v.len()] } else { gauss(v, sigma) } };
            let (qx, qy, qt, qs) = (target(&px), target(&py), target(&th), target(&sg));
            (0..n)
                .map(|k| {
                    if prm.method == Method::Position {
                        return translate(qx[k] - px[k], qy[k] - py[k]);
                    }
                    let (sc, a) = ((qs[k] - sg[k]).exp(), qt[k] - th[k]);
                    let (sn, cs) = a.sin_cos();
                    // x -> q + sc R (x - p)
                    let (ra, rb) = (sc * cs, sc * sn);
                    [[ra, -rb, qx[k] - (ra * px[k] - rb * py[k])], [rb, ra, qy[k] - (rb * px[k] + ra * py[k])], [0.0, 0.0, 1.0]]
                })
                .collect()
        }
        Method::Perspective => {
            let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, aspect), (0.0, aspect)];
            let mut cum = vec![I3];
            for h in &s.hom {
                let m: M3 = [[h[0] as f64, h[1] as f64, h[2] as f64], [h[3] as f64, h[4] as f64, h[5] as f64], [h[6] as f64, h[7] as f64, 1.0]];
                let c = normalized(mul(&m, cum.last().unwrap()));
                cum.push(c);
            }
            // each frame corner's trajectory, smoothed
            let traj: Vec<[Vec<f64>; 2]> = corners
                .iter()
                .map(|&(x, y)| {
                    let pts: Vec<(f64, f64)> = cum.iter().map(|c| apply(c, x, y)).collect();
                    let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
                    let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
                    if prm.nomotion {
                        [vec![xs[reference]; n], vec![ys[reference]; n]]
                    } else {
                        [gauss(&xs, sigma), gauss(&ys, sigma)]
                    }
                })
                .collect();
            let src: Vec<(f64, f64)> = corners.to_vec();
            (0..n)
                .map(|k| {
                    let dst: Vec<(f64, f64)> = traj.iter().map(|t| (t[0][k], t[1][k])).collect();
                    let smooth = planar::homography(&src, &dst).unwrap_or(cum[k]);
                    match inv(&cum[k]) {
                        Some(ci) => normalized(mul(&smooth, &ci)),
                        None => I3,
                    }
                })
                .collect()
        }
    };
    let back: Vec<M3> = fwd.iter().map(|f| inv(f).unwrap_or(I3)).collect();
    let needed = back.iter().map(|b| needed_zoom(b, aspect)).fold(1.0, f64::max);
    let extra = prm.scale / 100.0;
    let (zoom, crop) = match prm.framing {
        Framing::AutoScale => (needed.min(prm.maxscale / 100.0) * extra, None),
        Framing::Crop => (extra, Some(1.0 / needed)),
        Framing::Stabilize | Framing::Fill => (extra, None),
    };
    let zi = inv(&zoom_about(zoom, cx, cy)).unwrap_or(I3);
    let inv_all: Vec<M3> = back.iter().map(|b| normalized(mul(b, &zi))).collect();
    Corr { t0: s.t0, fps: s.fps.max(1.0), aspect, inv: inv_all, needed, zoom, crop, fill: prm.framing == Framing::Fill, weak: weak_ranges(&s.conf) }
}

/// Corrections for an analysis and params, cached (renders ask every frame).
pub fn corrections(key: &str, s: &Stab, prm: &Params) -> Arc<Corr> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Corr>>>> = OnceLock::new();
    let c = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let ck = format!("{key}|{}|{}|{:?}", s.sim.len(), s.t0, prm);
    if let Some(v) = c.lock().get(&ck) {
        return v.clone();
    }
    let v = Arc::new(compute(s, prm));
    let mut g = c.lock();
    if g.len() > 24 {
        g.clear();
    }
    g.insert(ck, v.clone());
    v
}

/// Warps one decoded frame by the display -> source mapping `h` (isotropic fractions).
pub fn warp(src: &Pixmap, h: &M3, crop: Option<f64>, fill: bool) -> Pixmap {
    let (w, hh) = (src.width() as i32, src.height() as i32);
    let wf = w as f64;
    let aspect = hh as f64 / wf;
    let sd = src.data();
    let bg = if fill {
        // the edges: a blurred copy of the frame, a little larger
        let mut b = pixel::new_pixmap(w as u32, hh as u32);
        let k = 1.08f32;
        let m = resvg::tiny_skia::Transform::from_translate(w as f32 / 2.0, hh as f32 / 2.0).pre_scale(k, k).pre_translate(-(w as f32) / 2.0, -(hh as f32) / 2.0);
        pixel::draw_affine(&mut b, src, m, false);
        pixel::blur_pixmap(&mut b, (w as f32 / 60.0).max(2.0), 0);
        Some(b)
    } else {
        None
    };
    let mut out = pixel::new_pixmap(w as u32, hh as u32);
    let (cx, cy) = (0.5, aspect / 2.0);
    let half = crop.map(|c| (c / 2.0, c * aspect / 2.0));
    out.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let v = (y as f64 + 0.5) / wf;
        for x in 0..w as usize {
            let u = (x as f64 + 0.5) / wf;
            if let Some((hx, hy)) = half {
                if (u - cx).abs() > hx || (v - cy).abs() > hy {
                    continue;
                }
            }
            let (s, t) = apply(h, u, v);
            let px = pixel::sample(sd, w, hh, (s * wf) as f32, (t * wf) as f32);
            let o = &mut row[x * 4..x * 4 + 4];
            if px[3] < 254.5 {
                if let Some(b) = &bg {
                    let i = (y * w as usize + x) * 4;
                    let bd = &b.data()[i..i + 4];
                    let k = 1.0 - px[3] / 255.0;
                    for c in 0..4 {
                        o[c] = (px[c] + bd[c] as f32 * k).round().clamp(0.0, 255.0) as u8;
                    }
                    continue;
                }
            }
            for c in 0..4 {
                o[c] = px[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    pixel::fix_premul(out.data_mut());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaky(n: usize) -> Stab {
        // a camera that jitters left and right by 1% of the width every frame
        let sim = (1..n).map(|k| [1.0f32, 0.0, if k % 2 == 1 { 0.01 } else { -0.01 }, 0.0]).collect();
        let hom = (1..n).map(|k| [1.0f32, 0.0, if k % 2 == 1 { 0.01 } else { -0.01 }, 0.0, 1.0, 0.0, 0.0, 0.0]).collect();
        Stab { media: "m1".into(), t0: 0.0, fps: 30.0, w: 640, h: 360, sim, hom, conf: vec![1.0; n - 1] }
    }

    #[test]
    fn smoothing_removes_jitter_and_autoscale_hides_edges() {
        let s = shaky(61);
        for method in ["position", "similarity", "perspective"] {
            let p = Params::parse(50.0, method, "smooth", "autoscale", 150.0, 100.0);
            let c = compute(&s, &p);
            assert_eq!(c.inv.len(), 61);
            // frame 1 moved right by 0.01: the correction maps display back near that shift
            let (u, _) = apply(&c.inv[1], 0.5, 0.28125);
            assert!((u - 0.5).abs() < 0.02, "{method}: {u}");
            assert!(c.needed > 1.0 && c.needed < 1.1, "{method}: needed {}", c.needed);
            assert!((c.zoom - c.needed).abs() < 1e-9);
        }
    }

    #[test]
    fn no_motion_locks_to_the_middle_frame() {
        let s = shaky(11);
        let c = compute(&s, &Params::parse(50.0, "position", "nomotion", "stabilize", 150.0, 100.0));
        // frames 4 and 5 sit at different offsets; both map the same display point to their own content
        let (a, _) = apply(&c.inv[4], 0.5, 0.28);
        let (b, _) = apply(&c.inv[5], 0.5, 0.28);
        assert!((a - b).abs() > 0.005);
        assert!(c.crop.is_none() && (c.zoom - 1.0).abs() < 1e-9);
    }

    #[test]
    fn gaussian_keeps_constants() {
        let v = vec![3.0; 20];
        assert!(gauss(&v, 4.0).iter().all(|x| (x - 3.0).abs() < 1e-9));
    }
}
