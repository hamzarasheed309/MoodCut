//! The rest of After Effects' effects menu (MoodCut 1.6): channel tools that
//! read another layer (Blend, Calculations, Compound Arithmetic, Set Matte,
//! CC Composite), color tools (Color Neutralizer, Color Offset, Kernel, Color
//! Balance HLS, Color Link, Color Stabilizer, Overbrights, Compander), blurs
//! (Radial Fast Blur, Reduce Interlace Flicker, Camera-Shake Deblur), the
//! distortions (Bezier Warp, Mesh Warp, Bend It, Bender, Blobbylize, Griddler,
//! Ripple Pulse, Slant, Smear, Liquify, Rolling Shutter Repair, Detail-preserving
//! Upscale, Basic 3D, Environment), keys and mattes (Color Difference Key,
//! Difference Matte, Simple Wire Removal, Refine Matte, Roto Brush), Content-Aware
//! Fill, Match Grain, stylize (Burn Film, Color Emboss, Mr. Smoothie, RepeTile,
//! Texturize), transitions (Glass Wipe, Radial Scale Wipe, Scale Wipe, Twister,
//! WarpoMatic) and immersive video (VR Converter, Rotate Sphere, Plane to
//! Sphere). Layer parameters (`map=`, `with=`, `from=`) read another layer of the
//! comp where it sits in the frame. Spatial parameters are comp px.

use super::effects::{hash2, hsl_to_rgb, layer_param, luma, rgb_to_hsl, smoothstep, FxCtx};
use super::eval::Ev;
use super::fx_ae::{layer_box, map_px, put, remap_out, straight, to_frame};
use super::noise::{fbm, Kind};
use super::pixel::{blur_mask, blur_pixmap, new_pixmap, sample, IRect, LayerBuf, Pm};
use crate::model::project::{Effect, Props};
use rayon::prelude::*;
use std::f32::consts::PI;

// ------------------------------------------------------------------ helpers

/// Straight color of a buffer at output px (transparent outside it).
#[inline]
fn at(lb: &LayerBuf, gx: i32, gy: i32) -> [f32; 4] {
    let (lx, ly) = (gx - lb.x, gy - lb.y);
    if lx < 0 || ly < 0 || lx >= lb.w() as i32 || ly >= lb.h() as i32 {
        return [0.0; 4];
    }
    let i = ((ly * lb.w() as i32 + lx) * 4) as usize;
    straight(&lb.pm.get().data()[i..i + 4])
}

#[inline]
fn lum4(c: [f32; 4]) -> f32 {
    luma(c[0], c[1], c[2])
}

/// Straight 0..1 color from a premultiplied 0..255 sample.
#[inline]
fn unpm(s: [f32; 4]) -> [f32; 4] {
    if s[3] <= 0.0 {
        return [0.0; 4];
    }
    [s[0] / s[3], s[1] / s[3], s[2] / s[3], s[3] / 255.0]
}

/// Blend modes on straight RGB (0..1): `top` over `base`.
pub(crate) fn blend_rgb(mode: &str, b: [f32; 3], t: [f32; 3]) -> [f32; 3] {
    let y = |c: [f32; 3]| luma(c[0], c[1], c[2]);
    let per = |f: &dyn Fn(f32, f32) -> f32| [f(b[0], t[0]), f(b[1], t[1]), f(b[2], t[2])];
    let set_l = |c: [f32; 3], l: f32| {
        let d = l - y(c);
        [c[0] + d, c[1] + d, c[2] + d]
    };
    match mode {
        "multiply" => per(&|b, t| b * t),
        "screen" => per(&|b, t| 1.0 - (1.0 - b) * (1.0 - t)),
        "overlay" => per(&|b, t| if b < 0.5 { 2.0 * b * t } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - t) }),
        "hardlight" => per(&|b, t| if t < 0.5 { 2.0 * b * t } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - t) }),
        "softlight" => per(&|b, t| (1.0 - 2.0 * t) * b * b + 2.0 * t * b),
        "darken" => per(&|b, t| b.min(t)),
        "lighten" => per(&|b, t| b.max(t)),
        "difference" => per(&|b, t| (b - t).abs()),
        "exclusion" => per(&|b, t| b + t - 2.0 * b * t),
        "colordodge" => per(&|b, t| if t >= 1.0 { 1.0 } else { (b / (1.0 - t)).min(1.0) }),
        "colorburn" => per(&|b, t| if t <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / t).min(1.0) }),
        "add" | "lineardodge" => per(&|b, t| b + t),
        "subtract" => per(&|b, t| b - t),
        "divide" => per(&|b, t| if t <= 0.0 { 1.0 } else { b / t }),
        "linearburn" => per(&|b, t| b + t - 1.0),
        "linearlight" => per(&|b, t| b + 2.0 * t - 1.0),
        "vividlight" => per(&|b, t| if t < 0.5 { if t <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / (2.0 * t)).min(1.0) } } else if t >= 1.0 { 1.0 } else { (b / (2.0 * (1.0 - t))).min(1.0) }),
        "pinlight" => per(&|b, t| if t < 0.5 { b.min(2.0 * t) } else { b.max(2.0 * t - 1.0) }),
        "hardmix" => per(&|b, t| if b + t >= 1.0 { 1.0 } else { 0.0 }),
        "darkercolor" => if y(t) < y(b) { t } else { b },
        "lightercolor" => if y(t) > y(b) { t } else { b },
        "luminosity" => set_l(b, y(t)),
        "color" => set_l(t, y(b)),
        "hue" | "saturation" => {
            let (hb, sb, lb) = rgb_to_hsl(b[0], b[1], b[2]);
            let (ht, st, _) = rgb_to_hsl(t[0], t[1], t[2]);
            let (r, g, bb) = if mode == "hue" { hsl_to_rgb(ht, sb, lb) } else { hsl_to_rgb(hb, st, lb) };
            [r, g, bb]
        }
        _ => t,
    }
}

/// A frame-sized-or-larger buffer aligned to the layer buffer for drawing.
fn other_at(other: &LayerBuf, x: i32, y: i32) -> [f32; 4] {
    at(other, x, y)
}

/// Inverse-maps every pixel through a deformed grid: `dst[(j*(n+1)+i)]` is where the
/// layer-box point (i/n, j/m) lands (output px). Triangles are filled from the source.
pub(crate) fn mesh_warp(lb: &mut LayerBuf, cx: &FxCtx, n: usize, m: usize, dst: &[(f32, f32)]) {
    let (bx, by, bw, bh) = layer_box(lb);
    let src = lb.pm.get().clone();
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let sd = src.data();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in dst {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let frame = IRect { x: -cx.out_w / 4, y: -cx.out_h / 4, w: cx.out_w * 3 / 2, h: cx.out_h * 3 / 2 };
    let r = IRect { x: x0.floor() as i32 - 1, y: y0.floor() as i32 - 1, w: (x1 - x0).ceil() as i32 + 3, h: (y1 - y0).ceil() as i32 + 3 }.intersect(&frame);
    if r.is_empty() {
        *lb = LayerBuf { pm: Pm::Owned(new_pixmap(1, 1)), x: lb.x, y: lb.y };
        return;
    }
    let mut out = new_pixmap(r.w as u32, r.h as u32);
    let ow = r.w as usize;
    // per row: collect triangles touching it (bounding boxes)
    struct Tri {
        p: [(f32, f32); 3],
        s: [(f32, f32); 3],
        y0: f32,
        y1: f32,
    }
    let mut tris = vec![];
    for j in 0..m {
        for i in 0..n {
            let id = |a: usize, b: usize| b * (n + 1) + a;
            let sp = |a: usize, b: usize| (bx + bw * a as f32 / n as f32, by + bh * b as f32 / m as f32);
            let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            for (q, s) in [([a, b, c], [sp(i, j), sp(i + 1, j), sp(i + 1, j + 1)]), ([a, c, d], [sp(i, j), sp(i + 1, j + 1), sp(i, j + 1)])] {
                let p = [dst[q[0]], dst[q[1]], dst[q[2]]];
                let y0 = p.iter().map(|v| v.1).fold(f32::MAX, f32::min);
                let y1 = p.iter().map(|v| v.1).fold(f32::MIN, f32::max);
                tris.push(Tri { p, s, y0, y1 });
            }
        }
    }
    out.data_mut().par_chunks_mut(ow * 4).enumerate().for_each(|(yy, row)| {
        let gy = (yy as i32 + r.y) as f32 + 0.5;
        for t in tris.iter().filter(|t| t.y0 <= gy + 0.5 && t.y1 >= gy - 0.5) {
            let [(ax, ay), (bxx, byy), (cxx, cyy)] = t.p;
            let den = (byy - cyy) * (ax - cxx) + (cxx - bxx) * (ay - cyy);
            if den.abs() < 1e-6 {
                continue;
            }
            let xs = [ax, bxx, cxx];
            let (mn, mx) = (xs.iter().fold(f32::MAX, |a, b| a.min(*b)), xs.iter().fold(f32::MIN, |a, b| a.max(*b)));
            let (xa, xb) = ((mn.floor() as i32 - r.x).max(0), ((mx.ceil() as i32 - r.x) + 1).min(r.w));
            for xx in xa..xb {
                let gx = (xx + r.x) as f32 + 0.5;
                let w1 = ((byy - cyy) * (gx - cxx) + (cxx - bxx) * (gy - cyy)) / den;
                let w2 = ((cyy - ay) * (gx - cxx) + (ax - cxx) * (gy - cyy)) / den;
                let w3 = 1.0 - w1 - w2;
                if w1 < -1e-4 || w2 < -1e-4 || w3 < -1e-4 {
                    continue;
                }
                let sx = w1 * t.s[0].0 + w2 * t.s[1].0 + w3 * t.s[2].0;
                let sy = w1 * t.s[0].1 + w2 * t.s[1].1 + w3 * t.s[2].1;
                let s = sample(sd, sw, sh, sx - lb.x as f32, sy - lb.y as f32);
                let o = &mut row[xx as usize * 4..xx as usize * 4 + 4];
                if s[3] > o[3] as f32 {
                    for k in 0..4 {
                        o[k] = s[k].round().clamp(0.0, 255.0) as u8;
                    }
                    for k in 0..3 {
                        o[k] = o[k].min(o[3]);
                    }
                }
            }
        }
    });
    *lb = LayerBuf { pm: Pm::Owned(out), x: r.x, y: r.y };
}

/// Inverse mapping with an output canvas covering the whole frame (and the layer).
fn remap_frame(lb: &mut LayerBuf, cx: &FxCtx, f: impl Fn(f32, f32) -> Option<(f32, f32)> + Sync) {
    to_frame(lb, cx);
    remap_out(lb, f);
}

fn soft_cut(edge: f32, soft: f32, v: f32) -> f32 {
    if soft <= 1e-4 {
        return if v >= edge { 1.0 } else { 0.0 };
    }
    smoothstep(edge - soft / 2.0, edge + soft / 2.0, v)
}

/// Multiplies alpha (and color) by `k(gx, gy, straight color)`.
fn matte_by(lb: &mut LayerBuf, k: impl Fn(f32, f32, [f32; 4]) -> f32 + Sync) {
    let (ox, oy) = (lb.x, lb.y);
    map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
        let a = c[3] * k(x, y, c).clamp(0.0, 1.0);
        [c[0], c[1], c[2], a]
    });
}

fn parse_pts(s: &str) -> Vec<(f32, f32)> {
    s.split_whitespace().filter_map(|q| q.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?)))).collect()
}

// ------------------------------------------------------------------ CC Composite / Content-Aware Fill

/// CC Composite: the original (before the layer's effects) back over the result.
pub fn cc_composite(e: &Effect, lb: &mut LayerBuf, orig: &LayerBuf, cx: &FxCtx) {
    let Some(def) = crate::model::schema::effect("cccomposite") else { return };
    let ev = cx.ev.with_lists(&[def.params]);
    let p = &e.props;
    let op = ev.f(p, "opacity");
    let mode = ev.str(p, "mode");
    let rgb_only = ev.bool(p, "rgbOnly");
    lb.expand_to(lb.rect().union(&orig.rect()));
    let (ox, oy) = (lb.x, lb.y);
    let w = lb.w() as usize;
    lb.pm.make_mut().data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let px = &mut row[x * 4..x * 4 + 4];
            let base = straight(px);
            let top = at(orig, x as i32 + ox, y as i32 + oy);
            let ta = top[3] * op;
            if ta <= 0.0 {
                continue;
            }
            let mixed = if base[3] > 0.0 { blend_rgb(&mode, [base[0], base[1], base[2]], [top[0], top[1], top[2]]) } else { [top[0], top[1], top[2]] };
            let a = if rgb_only { base[3] } else { ta + base[3] * (1.0 - ta) };
            if a <= 0.0 {
                continue;
            }
            let k = if rgb_only { ta } else { ta / a };
            let c: Vec<f32> = (0..3).map(|i| base[i] + (mixed[i] - base[i]) * k).collect();
            put(px, c[0], c[1], c[2], a);
        }
    });
}

/// Content-Aware Fill: fills the `hole` (buffer-sized alpha, or the layer's transparent
/// holes inside its box) from the surroundings: a pull-push pyramid fill (edge), plus
/// the surface's grain (surface), or patches of nearby texture (object).
pub fn content_fill(ev: &Ev, p: &Props, lb: &mut LayerBuf, hole: Option<Vec<u8>>, cx: &FxCtx) {
    let s = cx.scale;
    let pm = lb.pm.make_mut();
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut hm: Vec<u8> = match hole {
        Some(hm) if hm.len() == w * h => hm,
        _ => pm.data().chunks_exact(4).map(|px| 255 - px[3]).collect(),
    };
    if !hm.iter().any(|v| *v > 8) {
        return;
    }
    // grow the hole
    let grow = (ev.f(p, "expand") * s).round() as usize;
    if grow > 0 {
        hm = super::fx_ae::minmax_plane(&hm, w, h, grow, true);
    }
    let method = ev.str(p, "method");
    // known pixels: color + weight; the hole is unknown
    let data = pm.data().to_vec();
    let mut col: Vec<[f32; 4]> = (0..w * h).map(|i| {
        let k = 1.0 - hm[i] as f32 / 255.0;
        let c = straight(&data[i * 4..i * 4 + 4]);
        let wt = if k > 0.5 && c[3] > 0.0 { 1.0 } else { 0.0 };
        [c[0] * wt, c[1] * wt, c[2] * wt, wt]
    }).collect();
    // pull: average down
    let mut levels: Vec<(Vec<[f32; 4]>, usize, usize)> = vec![(col.clone(), w, h)];
    while levels.last().map(|l| l.1 > 2 || l.2 > 2).unwrap_or(false) && levels.len() < 14 {
        let (prev, pw, ph) = levels.last().unwrap();
        let (nw, nh) = (pw.div_ceil(2), ph.div_ceil(2));
        let mut nx = vec![[0.0f32; 4]; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0.0f32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(pw - 1), (y * 2 + dy).min(ph - 1));
                    let v = prev[sy * pw + sx];
                    for k in 0..4 {
                        acc[k] += v[k];
                    }
                }
                nx[y * nw + x] = acc;
            }
        }
        levels.push((nx, nw, nh));
    }
    // push: fill unknowns from the coarser level
    for li in (0..levels.len() - 1).rev() {
        let (coarse, cw, ch) = levels[li + 1].clone();
        let (fine, fw, fh) = &mut levels[li];
        for y in 0..*fh {
            for x in 0..*fw {
                let v = &mut fine[y * *fw + x];
                if v[3] >= 0.999 {
                    continue;
                }
                let c = coarse[(y / 2).min(ch - 1) * cw + (x / 2).min(cw - 1)];
                if c[3] > 0.0 {
                    let k = 1.0 - v[3].min(1.0);
                    for q in 0..3 {
                        v[q] += c[q] / c[3] * k;
                    }
                    v[3] += k;
                }
            }
        }
    }
    col = levels.swap_remove(0).0;
    let seed = ev.num(p, "seed") as u64;
    // object: copy patches from just outside the hole, by offset vectors per tile
    let object = method == "object";
    let surface = method == "surface" || object;
    // local grain strength of the surroundings
    let grain = if surface {
        let mut acc = 0.0f32;
        let mut n = 0.0f32;
        for y in (1..h.saturating_sub(1)).step_by(3) {
            for x in (1..w.saturating_sub(1)).step_by(3) {
                let i = y * w + x;
                if hm[i] < 8 && data[i * 4 + 3] > 0 {
                    let c = lum4(straight(&data[i * 4..i * 4 + 4]));
                    let r = lum4(straight(&data[(i + 1) * 4..(i + 1) * 4 + 4]));
                    acc += (c - r).abs();
                    n += 1.0;
                }
            }
        }
        if n > 0.0 { (acc / n).min(0.2) } else { 0.0 }
    } else {
        0.0
    };
    let tile = (24.0 * s).max(6.0) as usize;
    let out = pm.data_mut();
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let i = y * w + x;
            let k = hm[i] as f32 / 255.0;
            if k <= 0.0 {
                continue;
            }
            let mut c = col[i];
            if c[3] <= 0.0 {
                continue;
            }
            c = [c[0] / c[3], c[1] / c[3], c[2] / c[3], 1.0];
            if object {
                // texture: the same spot of a tile just outside, minus its own smooth fill
                let (tx, ty) = (x / tile, y / tile);
                let hsh = hash2(tx as u32, ty as u32, seed);
                let ang = (hsh & 0xffff) as f32 / 65535.0 * PI * 2.0;
                let dist = tile as f32 * 2.5;
                for step in 1..8 {
                    let (sx, sy) = (x as f32 + ang.cos() * dist * step as f32, y as f32 + ang.sin() * dist * step as f32);
                    if sx < 0.0 || sy < 0.0 || sx >= w as f32 || sy >= h as f32 {
                        break;
                    }
                    let j = sy as usize * w + sx as usize;
                    if hm[j] < 8 && data[j * 4 + 3] > 0 {
                        let src = straight(&data[j * 4..j * 4 + 4]);
                        let fill = col[j];
                        if fill[3] > 0.0 {
                            for q in 0..3 {
                                c[q] += (src[q] - fill[q] / fill[3]) * 0.9;
                            }
                        }
                        break;
                    }
                }
            } else if surface && grain > 0.0 {
                let n = (hash2(x as u32, y as u32, seed ^ 0x51) & 0xffff) as f32 / 65535.0 - 0.5;
                for q in 0..3 {
                    c[q] += n * grain * 2.0;
                }
            }
            let px = &mut row[x * 4..x * 4 + 4];
            let o = straight(px);
            let a = o[3] + (1.0 - o[3]) * k;
            let mix = |q: usize| o[q] * (1.0 - k) + c[q] * k;
            put(px, mix(0), mix(1), mix(2), a.max(o[3]));
        }
    });
}

// ------------------------------------------------------------------ Roto Brush

/// Color-model segmentation from foreground / background sample points.
fn roto(ev: &Ev, p: &Props, lb: &mut LayerBuf, s: f32) {
    let fg: Vec<(f32, f32)> = parse_pts(&ev.str(p, "fg")).into_iter().map(|(x, y)| (x * s, y * s)).collect();
    let bg: Vec<(f32, f32)> = parse_pts(&ev.str(p, "bg")).into_iter().map(|(x, y)| (x * s, y * s)).collect();
    if fg.is_empty() {
        return;
    }
    let (ox, oy) = (lb.x, lb.y);
    let pm = lb.pm.make_mut();
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data().to_vec();
    let rad = (ev.f(p, "radius") * s).max(1.0);
    let samples = |pts: &[(f32, f32)]| -> Vec<[f32; 3]> {
        let mut v = vec![];
        for &(px, py) in pts {
            let (cx0, cy0) = (px - ox as f32, py - oy as f32);
            let r = rad as i32;
            for dy in (-r..=r).step_by((r / 3).max(1) as usize) {
                for dx in (-r..=r).step_by((r / 3).max(1) as usize) {
                    let (x, y) = (cx0 as i32 + dx, cy0 as i32 + dy);
                    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || (dx * dx + dy * dy) as f32 > rad * rad {
                        continue;
                    }
                    let c = straight(&data[(y as usize * w + x as usize) * 4..][..4]);
                    if c[3] > 0.0 {
                        v.push([c[0], c[1], c[2]]);
                    }
                }
            }
        }
        v
    };
    let fs = samples(&fg);
    let mut bs = samples(&bg);
    if bs.is_empty() {
        // no background strokes: the frame's border is the background
        for x in (0..w).step_by((w / 24).max(1)) {
            for y in [0, h - 1] {
                let c = straight(&data[(y * w + x) * 4..][..4]);
                bs.push([c[0], c[1], c[2]]);
            }
        }
    }
    if fs.is_empty() || bs.is_empty() {
        return;
    }
    let near = |set: &[[f32; 3]], c: [f32; 3]| set.iter().map(|q| (q[0] - c[0]).powi(2) * 0.6 + (q[1] - c[1]).powi(2) + (q[2] - c[2]).powi(2) * 0.5).fold(f32::MAX, f32::min).sqrt();
    let spatial = ev.f(p, "spatial");
    let shift = ev.f(p, "shift");
    let diag = ((w * w + h * h) as f32).sqrt();
    let mut prob: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let c = straight(&data[i * 4..i * 4 + 4]);
            let (x, y) = ((i % w) as f32 + ox as f32, (i / w) as f32 + oy as f32);
            let (df, db) = (near(&fs, [c[0], c[1], c[2]]), near(&bs, [c[0], c[1], c[2]]));
            let pc = db / (df + db + 1e-4);
            let dist = |pts: &[(f32, f32)]| pts.iter().map(|q| ((q.0 - x).powi(2) + (q.1 - y).powi(2)).sqrt()).fold(f32::MAX, f32::min);
            let (sf, sb) = (dist(&fg), if bg.is_empty() { diag * 0.25 } else { dist(&bg) });
            let ps = sb / (sf + sb + 1e-4);
            (pc * (1.0 - spatial) + ps * spatial + shift * 0.5).clamp(0.0, 1.0)
        })
        .collect();
    // keep the regions connected to a foreground stroke
    let mut keep = vec![false; w * h];
    let mut stack: Vec<usize> = fg.iter().filter_map(|&(x, y)| {
        let (lx, ly) = (x as i32 - ox, y as i32 - oy);
        (lx >= 0 && ly >= 0 && (lx as usize) < w && (ly as usize) < h).then(|| ly as usize * w + lx as usize)
    }).collect();
    while let Some(i) = stack.pop() {
        if keep[i] || prob[i] < 0.35 {
            continue;
        }
        keep[i] = true;
        let (x, y) = (i % w, i / w);
        if x > 0 { stack.push(i - 1); }
        if x + 1 < w { stack.push(i + 1); }
        if y > 0 { stack.push(i - w); }
        if y + 1 < h { stack.push(i + w); }
    }
    let mut m: Vec<u8> = (0..w * h).map(|i| if keep[i] { (soft_cut(0.5, 0.3, prob[i]) * 255.0) as u8 } else { 0 }).collect();
    blur_mask(&mut m, w, h, (ev.f(p, "smooth") + ev.f(p, "feather")) * s / 2.0);
    prob.clear();
    let view = ev.str(p, "view");
    let out = pm.data_mut();
    out.par_chunks_mut(4).enumerate().for_each(|(i, px)| {
        let k = m[i] as f32 / 255.0;
        if view == "matte" {
            let v = (k * 255.0) as u8;
            px.copy_from_slice(&[v, v, v, 255]);
        } else {
            for c in px.iter_mut() {
                *c = (*c as f32 * k).round() as u8;
            }
        }
    });
}

// ------------------------------------------------------------------ apply

/// Variants of older effects that read another layer (`map=`): Gradient Wipe /
/// Image Wipe, Displacement Map, Compound Blur and Glass. Returns false when the
/// effect has no map set (the effect's own version runs).
pub fn apply_mapped(name: &str, ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) -> bool {
    if !matches!(name, "gradientwipe" | "displacemap" | "compoundblur" | "glass") {
        return false;
    }
    let Some(map) = layer_param(cx, ev, p, "map") else { return false };
    let s = cx.scale;
    let (ox, oy) = (lb.x, lb.y);
    match name {
        "gradientwipe" => {
            let pr = ev.f(p, "completion") / 100.0;
            let soft = ev.f(p, "soft");
            let inv = ev.bool(p, "invert");
            matte_by(lb, |x, y, _| {
                let m = at(&map, x as i32, y as i32);
                let l = lum4(m);
                let l = if inv { 1.0 - l } else { l };
                soft_cut(-soft / 2.0 + pr * (1.0 + soft), soft, l)
            });
        }
        "displacemap" => {
            let by_ = ev.str(p, "by");
            let (hx, vy) = (ev.f(p, "h") * s, ev.f(p, "v") * s);
            remap_out(lb, |x, y| {
                let c = at(&map, x as i32, y as i32);
                let m = if by_ == "noise" { lum4(c) } else { super::fx_ae::channel_of(&by_, c) } - 0.5;
                Some((x + m * hx * 2.0, y + m * vy * 2.0))
            });
        }
        "compoundblur" => {
            let mx = ev.f(p, "max") * s / 2.0;
            if mx < 0.3 {
                return true;
            }
            let inv = ev.bool(p, "invert");
            let pm = lb.pm.make_mut();
            let lv: Vec<resvg::tiny_skia::Pixmap> = (0..4)
                .map(|i| {
                    let mut b = pm.clone();
                    let sg = mx * i as f32 / 3.0;
                    if sg > 0.3 {
                        blur_pixmap(&mut b, sg, 0);
                    }
                    b
                })
                .collect();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    let l = lum4(at(&map, x as i32 + ox, y as i32 + oy));
                    let l = if inv { 1.0 - l } else { l };
                    let f = (l.clamp(0.0, 1.0) * 3.0).min(2.999);
                    let k = f.floor() as usize;
                    let t = f - k as f32;
                    for c in 0..4 {
                        row[x * 4 + c] = (lv[k].data()[i + c] as f32 * (1.0 - t) + lv[k + 1].data()[i + c] as f32 * t + 0.5) as u8;
                    }
                }
            });
        }
        _ => {
            // glass with a bump layer: the map's brightness as the surface
            let (w, h) = (lb.w() as usize, lb.h() as usize);
            let mut lum: Vec<u8> = (0..w * h).map(|i| (lum4(at(&map, (i % w) as i32 + ox, (i / w) as i32 + oy)) * 255.0) as u8).collect();
            blur_mask(&mut lum, w, h, (ev.f(p, "soft") * s / 2.0).max(0.3));
            let height = ev.f(p, "height");
            let disp = ev.f(p, "displace") * s;
            let ang = ev.f(p, "angle").to_radians();
            let (lx, ly) = (ang.cos(), ang.sin());
            let (light, spec) = (ev.f(p, "light"), ev.f(p, "specular"));
            let pm = lb.pm.make_mut();
            let src = pm.data().to_vec();
            let g = |x: i32, y: i32| lum[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize] as f32 / 255.0;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w as i32 {
                    let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let gx = (g(x + 1, y) - g(x - 1, y)) * height * 4.0;
                    let gy = (g(x, y + 1) - g(x, y - 1)) * height * 4.0;
                    let c = unpm(sample(&src, w as i32, h as i32, x as f32 + 0.5 + gx * disp, y as f32 + 0.5 + gy * disp));
                    let c = if c[3] > 0.0 { c } else { straight(o) };
                    let nd = (-(gx * lx + gy * ly)).max(-1.0);
                    let sh = 1.0 + nd * light * 0.5;
                    let sp = nd.max(0.0).powi(8) * spec;
                    let a = o[3] as f32 / 255.0;
                    put(o, c[0] * sh + sp, c[1] * sh + sp, c[2] * sh + sp, a);
                }
            });
        }
    }
    true
}

pub fn apply(name: &str, ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) -> bool {
    let s = cx.scale;
    let (ox, oy) = (lb.x, lb.y);
    match name {
        // ---------------------------------------------------------- blur
        "radialfastblur" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let amt = ev.f(p, "amount") / 100.0;
            if amt <= 0.001 {
                return true;
            }
            let mode = ev.str(p, "zoom");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x, lb.y);
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            let n = 28;
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w as usize {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let mut acc = [0.0f32; 4];
                    let mut best: Option<[f32; 4]> = None;
                    for k in 0..n {
                        let f = 1.0 - amt * 0.6 * k as f32 / n as f32;
                        let (sx, sy) = (ccx + (gx - ccx) * f, ccy + (gy - ccy) * f);
                        let sp = sample(&src, w, h, sx - ox as f32, sy - oy as f32);
                        match mode.as_str() {
                            "brightest" | "darkest" => {
                                let l = sp[0] + sp[1] + sp[2];
                                let fade = 1.0 - k as f32 / n as f32 * 0.5;
                                let sp = [sp[0] * fade, sp[1] * fade, sp[2] * fade, sp[3] * fade];
                                let better = best.map(|b| if mode == "brightest" { l > b[0] + b[1] + b[2] } else { l < b[0] + b[1] + b[2] && sp[3] > 0.0 }).unwrap_or(true);
                                if better {
                                    best = Some(sp);
                                }
                            }
                            _ => {
                                for q in 0..4 {
                                    acc[q] += sp[q];
                                }
                            }
                        }
                    }
                    let o = &mut row[x * 4..x * 4 + 4];
                    let v = best.unwrap_or([acc[0] / n as f32, acc[1] / n as f32, acc[2] / n as f32, acc[3] / n as f32]);
                    for q in 0..4 {
                        o[q] = v[q].round().clamp(0.0, 255.0) as u8;
                    }
                    for q in 0..3 {
                        o[q] = o[q].min(o[3]);
                    }
                }
            });
        }
        "reduceflicker" => {
            let sg = ev.f(p, "softness") * s * 0.5;
            if sg > 0.3 {
                blur_pixmap(lb.pm.make_mut(), sg, 2);
            }
        }
        "deblur" => {
            let amt = ev.f(p, "amount");
            let r = ev.f(p, "radius") * s;
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let mut acc = [0.0f32; 4];
                    let n = 9;
                    for k in 0..n {
                        let d = (k as f32 / (n - 1) as f32 - 0.5) * r;
                        let sp = sample(&src, w, h, x as f32 + 0.5 + cs * d, y as f32 + 0.5 + sn * d);
                        for q in 0..4 {
                            acc[q] += sp[q] / n as f32;
                        }
                    }
                    for q in 0..3 {
                        let v = o[q] as f32 + (o[q] as f32 - acc[q]) * amt;
                        o[q] = v.round().clamp(0.0, o[3] as f32) as u8;
                    }
                }
            });
        }
        // ---------------------------------------------------------- channel
        "blend" => {
            let Some(other) = layer_param(cx, ev, p, "with") else { return true };
            let mode = ev.str(p, "mode");
            let k = ev.f(p, "amount");
            lb.expand_to(lb.rect().union(&other.rect()));
            let (ox, oy) = (lb.x, lb.y);
            map_any(lb, |x, y, c| {
                let o = other_at(&other, x as i32 + ox, y as i32 + oy);
                match mode.as_str() {
                    "crossfade" => lerp4(c, o, k),
                    "darken" | "lighten" => {
                        let m = blend_rgb(&mode, [c[0], c[1], c[2]], [o[0], o[1], o[2]]);
                        lerp4(c, [m[0], m[1], m[2], c[3]], k * o[3])
                    }
                    "coloronly" => {
                        let m = blend_rgb("color", [c[0], c[1], c[2]], [o[0], o[1], o[2]]);
                        lerp4(c, [m[0], m[1], m[2], c[3]], k * o[3])
                    }
                    _ => {
                        let (ho, so, _) = rgb_to_hsl(o[0], o[1], o[2]);
                        let (_, sc, lc) = rgb_to_hsl(c[0], c[1], c[2]);
                        let _ = so;
                        let (r, g, b) = hsl_to_rgb(ho, sc, lc);
                        lerp4(c, [r, g, b, c[3]], k * o[3])
                    }
                }
            });
        }
        "calculations" => {
            let other = layer_param(cx, ev, p, "with");
            let (ic, sc) = (ev.str(p, "input"), ev.str(p, "second"));
            let mode = ev.str(p, "mode");
            let op = ev.f(p, "opacity");
            let (inv, inv2) = (ev.bool(p, "invert"), ev.bool(p, "invertSecond"));
            let keep = ev.bool(p, "preserve");
            let pick = |ch: &str, c: [f32; 4], invert: bool| -> [f32; 4] {
                let v = |x: f32| if invert { 1.0 - x } else { x };
                match ch {
                    "rgba" => [v(c[0]), v(c[1]), v(c[2]), c[3]],
                    "gray" => { let l = v(lum4(c)); [l, l, l, c[3]] }
                    "red" => [v(c[0]), v(c[0]), v(c[0]), c[3]],
                    "green" => [v(c[1]), v(c[1]), v(c[1]), c[3]],
                    "blue" => [v(c[2]), v(c[2]), v(c[2]), c[3]],
                    _ => [v(c[3]), v(c[3]), v(c[3]), 1.0],
                }
            };
            map_any(lb, |x, y, c| {
                let a = pick(&ic, c, inv);
                let o = match &other { Some(ol) => other_at(ol, x as i32 + ox, y as i32 + oy), None => c };
                let b = pick(&sc, o, inv2);
                let m = blend_rgb(&mode, [a[0], a[1], a[2]], [b[0], b[1], b[2]]);
                let k = op * b[3];
                let r = [a[0] + (m[0] - a[0]) * k, a[1] + (m[1] - a[1]) * k, a[2] + (m[2] - a[2]) * k];
                [r[0], r[1], r[2], if keep { c[3] } else { c[3].max(o[3] * op) }]
            });
        }
        "channelcombiner" => {
            let from = ev.str(p, "from");
            let to = ev.str(p, "to");
            let inv = ev.bool(p, "invert");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let (r, g, b) = (c[0], c[1], c[2]);
                let mut o = match from.as_str() {
                    "rgbtohls" => { let (h, s2, l) = rgb_to_hsl(r, g, b); [h, l, s2] }
                    "hlstorgb" => { let (r2, g2, b2) = hsl_to_rgb(r, b, g); [r2, g2, b2] }
                    "rgbtoyuv" => { let y = luma(r, g, b); [y, (b - y) * 0.565 + 0.5, (r - y) * 0.713 + 0.5] }
                    "yuvtorgb" => { let (y, u, v) = (r, g - 0.5, b - 0.5); [y + 1.403 * v, y - 0.344 * u - 0.714 * v, y + 1.770 * u] }
                    other => {
                        let v = match other {
                            "lightness" => { let (_, _, l) = rgb_to_hsl(r, g, b); l }
                            "hue" => rgb_to_hsl(r, g, b).0,
                            "saturation" => rgb_to_hsl(r, g, b).1,
                            "red" => r,
                            "green" => g,
                            "blue" => b,
                            "alpha" => c[3],
                            "max" => r.max(g).max(b),
                            _ => r.min(g).min(b),
                        };
                        match to.as_str() {
                            "red" => [v, g, b],
                            "green" => [r, v, b],
                            "blue" => [r, g, v],
                            "alpha" => return [r, g, b, if inv { 1.0 - v } else { v }],
                            _ => [v, v, v],
                        }
                    }
                };
                if inv {
                    o = [1.0 - o[0], 1.0 - o[1], 1.0 - o[2]];
                }
                [o[0], o[1], o[2], c[3]]
            });
        }
        "compoundarithmetic" => {
            let Some(other) = layer_param(cx, ev, p, "with") else { return true };
            let op = ev.str(p, "op");
            let chans = ev.str(p, "channels");
            let amt = ev.f(p, "amount");
            let f = |a: f32, b: f32| -> f32 {
                let (ia, ib) = ((a * 255.0) as u8, (b * 255.0) as u8);
                match op.as_str() {
                    "copy" => b,
                    "add" => a + b,
                    "subtract" => a - b,
                    "multiply" => a * b,
                    "difference" => (a - b).abs(),
                    "and" => (ia & ib) as f32 / 255.0,
                    "or" => (ia | ib) as f32 / 255.0,
                    "xor" => (ia ^ ib) as f32 / 255.0,
                    "lighten" | "max" => a.max(b),
                    "darken" | "min" => a.min(b),
                    "screen" => 1.0 - (1.0 - a) * (1.0 - b),
                    "overlay" => if a < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) },
                    _ => if b < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) },
                }
            };
            map_any(lb, |x, y, c| {
                let o = other_at(&other, x as i32 + ox, y as i32 + oy);
                let mut r = c;
                if chans != "alpha" {
                    for q in 0..3 {
                        r[q] = c[q] + (f(c[q], o[q]).clamp(0.0, 1.0) - c[q]) * amt;
                    }
                }
                if chans != "rgb" {
                    r[3] = c[3] + (f(c[3], o[3]).clamp(0.0, 1.0) - c[3]) * amt;
                }
                r
            });
        }
        "setmatte" => {
            let src = layer_param(cx, ev, p, "from");
            let ch = ev.str(p, "channel");
            let inv = ev.bool(p, "invert");
            let pre = ev.bool(p, "premultiply");
            map_any(lb, |x, y, c| {
                let m = match &src { Some(o) => other_at(o, x as i32 + ox, y as i32 + oy), None => c };
                let v = match ch.as_str() {
                    "alpha" => m[3],
                    "luma" => lum4(m) * if pre { m[3] } else { 1.0 },
                    "red" => m[0] * if pre { m[3] } else { 1.0 },
                    "green" => m[1] * if pre { m[3] } else { 1.0 },
                    "blue" => m[2] * if pre { m[3] } else { 1.0 },
                    "hue" => rgb_to_hsl(m[0], m[1], m[2]).0,
                    "lightness" => rgb_to_hsl(m[0], m[1], m[2]).2,
                    "saturation" => rgb_to_hsl(m[0], m[1], m[2]).1,
                    "full" => 1.0,
                    _ => 0.0,
                };
                let v = if inv { 1.0 - v } else { v };
                [c[0], c[1], c[2], if c[3] > 0.0 || ch == "full" { v.clamp(0.0, 1.0) } else { 0.0 }]
            });
        }
        "cccomposite" | "point3d" => {}
        // ---------------------------------------------------------- color
        "neutralizer" => {
            let zone = |k: &str| {
                let c = ev.color(p, k);
                let l = luma(c.r, c.g, c.b);
                [c.r - l, c.g - l, c.b - l]
            };
            let (zs, zm, zh) = (zone("shadows"), zone("midtones"), zone("highlights"));
            let amt = ev.f(p, "amount");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let l = lum4(c);
                let (ws, wh) = ((1.0 - l).powi(2), l * l);
                let wm = (1.0 - ws - wh).max(0.0);
                let mut o = c;
                for q in 0..3 {
                    o[q] = (c[q] - amt * (ws * zs[q] + wm * zm[q] + wh * zh[q])).clamp(0.0, 1.0);
                }
                o
            });
        }
        "coloroffset" => {
            let ph = [ev.f(p, "red") / 360.0, ev.f(p, "green") / 360.0, ev.f(p, "blue") / 360.0];
            if ph.iter().all(|v| v.abs() < 1e-6) {
                return true;
            }
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let f = |v: f32, k: f32| {
                    let t = (v + k).rem_euclid(2.0);
                    if t > 1.0 { 2.0 - t } else { t }
                };
                [f(c[0], ph[0] * 2.0), f(c[1], ph[1] * 2.0), f(c[2], ph[2] * 2.0), c[3]]
            });
        }
        "kernel" => {
            let k: Vec<f32> = ev.str(p, "matrix").split(|c: char| c.is_whitespace() || c == ',').filter_map(|v| v.parse().ok()).collect();
            if k.len() != 9 {
                return true;
            }
            let sc = { let v = ev.f(p, "scale"); if v.abs() < 1e-6 { 1.0 } else { v } };
            let off = ev.f(p, "offset");
            let gray = ev.bool(p, "gray");
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let mut acc = [0.0f32; 3];
                    for j in 0..3 {
                        for i in 0..3 {
                            let (sx, sy) = ((x as i32 + i - 1).clamp(0, w - 1), (y as i32 + j - 1).clamp(0, h - 1));
                            let c = straight(&src[((sy * w + sx) * 4) as usize..][..4]);
                            for q in 0..3 {
                                acc[q] += c[q] * k[(j * 3 + i) as usize];
                            }
                        }
                    }
                    let mut v = [acc[0] / sc + off, acc[1] / sc + off, acc[2] / sc + off];
                    if gray {
                        let l = luma(v[0], v[1], v[2]);
                        v = [l, l, l];
                    }
                    let a = o[3] as f32 / 255.0;
                    put(o, v[0], v[1], v[2], a);
                }
            });
        }
        "hlsbalance" => {
            let (dh, dl, ds) = (ev.f(p, "hue") / 360.0, ev.f(p, "lightness") / 100.0, ev.f(p, "saturation") / 100.0);
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let (h, s2, l) = rgb_to_hsl(c[0], c[1], c[2]);
                let l = if dl >= 0.0 { l + (1.0 - l) * dl } else { l * (1.0 + dl) };
                let s2 = if ds >= 0.0 { s2 + (1.0 - s2) * ds } else { s2 * (1.0 + ds) };
                let (r, g, b) = hsl_to_rgb((h + dh).rem_euclid(1.0), s2.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
                [r, g, b, c[3]]
            });
        }
        "colorlink" => {
            let Some(src) = layer_param(cx, ev, p, "from") else { return true };
            let mode = ev.str(p, "mode");
            let amt = ev.f(p, "amount");
            let k = sample_stat(&src, &ev.str(p, "sample"));
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let m = blend_rgb(&mode, [c[0], c[1], c[2]], k);
                [c[0] + (m[0] - c[0]) * amt, c[1] + (m[1] - c[1]) * amt, c[2] + (m[2] - c[2]) * amt, c[3]]
            });
        }
        "colorstabilizer" => {
            let pt = ev.vec(p, "point");
            let half = ev.f(p, "size") * s / 2.0;
            let (px0, py0) = (pt.0 as f32 * s, pt.1 as f32 * s);
            let (mut acc, mut n) = (0.0f32, 0.0f32);
            for y in (py0 - half) as i32..(py0 + half) as i32 {
                for x in (px0 - half) as i32..(px0 + half) as i32 {
                    let c = at(lb, x, y);
                    if c[3] > 0.0 {
                        acc += lum4(c);
                        n += 1.0;
                    }
                }
            }
            if n < 1.0 || acc <= 1e-4 {
                return true;
            }
            let gain = (ev.f(p, "level") / (acc / n)).clamp(0.25, 4.0);
            let g = 1.0 + (gain - 1.0) * ev.f(p, "amount");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| [c[0] * g, c[1] * g, c[2] * g, c[3]]);
        }
        "overbrights" => {
            let (hi, lo) = (ev.f(p, "threshold"), ev.f(p, "shadow"));
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                if c[0].max(c[1]).max(c[2]) >= hi {
                    [1.0, 0.0, 0.0, c[3]]
                } else if c[0].max(c[1]).max(c[2]) <= lo {
                    [0.0, 0.2, 1.0, c[3]]
                } else {
                    let l = lum4(c) * 0.6;
                    [l, l, l, c[3]]
                }
            });
        }
        "compander" => {
            let (cmp, exp) = (ev.f(p, "compress").max(0.1), ev.f(p, "expand").max(0.1));
            let f = move |v: f32| if v < 0.5 { 0.5 * (2.0 * v).max(0.0).powf(1.0 / exp) } else { 1.0 - 0.5 * (2.0 * (1.0 - v)).max(0.0).powf(cmp) };
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| [f(c[0]), f(c[1]), f(c[2]), c[3]]);
        }
        // ---------------------------------------------------------- distort
        "bezierwarp" => {
            let mut pts = parse_pts(&ev.str(p, "points"));
            if pts.len() != 12 {
                return true;
            }
            let bend = ev.vec(p, "bend");
            let (bx_, by_) = (bend.0 as f32, bend.1 as f32);
            for i in [1, 2] {
                pts[i].1 -= bx_;
            }
            for i in [7, 8] {
                pts[i].1 += bx_;
            }
            for i in [4, 5] {
                pts[i].0 += by_;
            }
            for i in [10, 11] {
                pts[i].0 -= by_;
            }
            let (bx, by, bw, bh) = layer_box(lb);
            let cub = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32), t: f32| {
                let u = 1.0 - t;
                (u * u * u * a.0 + 3.0 * u * u * t * b.0 + 3.0 * u * t * t * c.0 + t * t * t * d.0, u * u * u * a.1 + 3.0 * u * u * t * b.1 + 3.0 * u * t * t * c.1 + t * t * t * d.1)
            };
            let n = 24;
            let mut dst = Vec::with_capacity((n + 1) * (n + 1));
            for j in 0..=n {
                for i in 0..=n {
                    let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                    let top = cub(pts[0], pts[1], pts[2], pts[3], u);
                    let bot = cub(pts[9], pts[8], pts[7], pts[6], u);
                    let left = cub(pts[0], pts[11], pts[10], pts[9], v);
                    let right = cub(pts[3], pts[4], pts[5], pts[6], v);
                    let c00 = pts[0];
                    let c10 = pts[3];
                    let c11 = pts[6];
                    let c01 = pts[9];
                    let x = (1.0 - v) * top.0 + v * bot.0 + (1.0 - u) * left.0 + u * right.0 - ((1.0 - u) * (1.0 - v) * c00.0 + u * (1.0 - v) * c10.0 + u * v * c11.0 + (1.0 - u) * v * c01.0);
                    let y = (1.0 - v) * top.1 + v * bot.1 + (1.0 - u) * left.1 + u * right.1 - ((1.0 - u) * (1.0 - v) * c00.1 + u * (1.0 - v) * c10.1 + u * v * c11.1 + (1.0 - u) * v * c01.1);
                    dst.push((bx + x * bw, by + y * bh));
                }
            }
            mesh_warp(lb, cx, n, n, &dst);
        }
        "meshwarp" => {
            let rows = (ev.num(p, "rows").round() as usize).clamp(1, 20);
            let cols = (ev.num(p, "cols").round() as usize).clamp(1, 20);
            let amt = ev.f(p, "amount");
            let mut disp = vec![(0.0f32, 0.0f32); (cols + 1) * (rows + 1)];
            for mv in ev.str(p, "moves").split_whitespace() {
                let Some((ij, d)) = mv.split_once(':') else { continue };
                let (Some((i, j)), Some((dx, dy))) = (ij.split_once(','), d.split_once(',')) else { continue };
                let (Ok(i), Ok(j), Ok(dx), Ok(dy)) = (i.parse::<usize>(), j.parse::<usize>(), dx.parse::<f32>(), dy.parse::<f32>()) else { continue };
                if i <= cols && j <= rows {
                    disp[j * (cols + 1) + i] = (dx * s * amt, dy * s * amt);
                }
            }
            let (bx, by, bw, bh) = layer_box(lb);
            let fine = 6;
            let (n, m) = (cols * fine, rows * fine);
            let cr = |p0: f32, p1: f32, p2: f32, p3: f32, t: f32| 0.5 * (2.0 * p1 + (-p0 + p2) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t * t * t);
            let get = |i: i32, j: i32| disp[(j.clamp(0, rows as i32) as usize) * (cols + 1) + i.clamp(0, cols as i32) as usize];
            let mut dst = Vec::with_capacity((n + 1) * (m + 1));
            for jj in 0..=m {
                for ii in 0..=n {
                    let (u, v) = (ii as f32 / fine as f32, jj as f32 / fine as f32);
                    let (i0, j0) = (u.floor().min(cols as f32 - 1.0) as i32, v.floor().min(rows as f32 - 1.0) as i32);
                    let (tu, tv) = (u - i0 as f32, v - j0 as f32);
                    let mut d = (0.0f32, 0.0f32);
                    let mut rowv = [(0.0f32, 0.0f32); 4];
                    for (k, jr) in (j0 - 1..=j0 + 2).enumerate() {
                        let a = [get(i0 - 1, jr), get(i0, jr), get(i0 + 1, jr), get(i0 + 2, jr)];
                        rowv[k] = (cr(a[0].0, a[1].0, a[2].0, a[3].0, tu), cr(a[0].1, a[1].1, a[2].1, a[3].1, tu));
                    }
                    d.0 = cr(rowv[0].0, rowv[1].0, rowv[2].0, rowv[3].0, tv);
                    d.1 = cr(rowv[0].1, rowv[1].1, rowv[2].1, rowv[3].1, tv);
                    dst.push((bx + bw * ii as f32 / n as f32 + d.0, by + bh * jj as f32 / m as f32 + d.1));
                }
            }
            mesh_warp(lb, cx, n, m, &dst);
        }
        "bendit" | "bender" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (a, b) = if name == "bendit" { (ev.vec(p, "start"), ev.vec(p, "end")) } else { (ev.vec(p, "base"), ev.vec(p, "top")) };
            let a = (bx + a.0 as f32 * bw, by + a.1 as f32 * bh);
            let b = (bx + b.0 as f32 * bw, by + b.1 as f32 * bh);
            let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1.0);
            let dir = ((b.0 - a.0) / l, (b.1 - a.1) / l);
            let nrm = (-dir.1, dir.0);
            if name == "bender" {
                let amt = ev.f(p, "amount") / 100.0 * l;
                let style = ev.str(p, "style");
                remap_frame(lb, cx, |x, y| {
                    let (rx, ry) = (x - a.0, y - a.1);
                    let t = rx * dir.0 + ry * dir.1;
                    let tt = (t / l).clamp(0.0, 1.0);
                    if t < 0.0 {
                        return Some((x, y));
                    }
                    let f = match style.as_str() {
                        "marilyn" => (tt * PI).sin() * tt,
                        "sharp" => ((tt - 0.5) * 2.0).max(0.0),
                        "boxer" => tt.powi(3),
                        _ => tt * tt,
                    };
                    let off = amt * f + if t > l { amt * 2.0 * (t - l) / l * if style == "bend" { 1.0 } else { 0.0 } } else { 0.0 };
                    Some((x - nrm.0 * off, y - nrm.1 * off))
                });
                return true;
            }
            let th = ev.f(p, "bend").to_radians();
            if th.abs() < 1e-4 {
                return true;
            }
            let sg = th.signum();
            let big = th.abs();
            let r = l / big;
            let n2 = (nrm.0 * sg, nrm.1 * sg);
            let c = (a.0 + n2.0 * r, a.1 + n2.1 * r);
            let rot = |v: (f32, f32), ang: f32| (v.0 * ang.cos() - v.1 * ang.sin(), v.0 * ang.sin() + v.1 * ang.cos());
            let ac = (a.0 - c.0, a.1 - c.1);
            let end = { let v = rot(ac, sg * big); (c.0 + v.0, c.1 + v.1) };
            let dir2 = rot(dir, sg * big);
            let nrm2 = rot(n2, sg * big);
            remap_frame(lb, cx, |x, y| {
                let (rx, ry) = (x - a.0, y - a.1);
                if rx * dir.0 + ry * dir.1 < 0.0 {
                    return Some((x, y));
                }
                let v = (x - c.0, y - c.1);
                let rho = (v.0 * v.0 + v.1 * v.1).sqrt();
                let ang = ((ac.0 * v.1 - ac.1 * v.0).atan2(ac.0 * v.0 + ac.1 * v.1) * sg).rem_euclid(2.0 * PI);
                if ang <= big {
                    let sarc = ang * r;
                    let d = r - rho;
                    return Some((a.0 + dir.0 * sarc + n2.0 * d, a.1 + dir.1 * sarc + n2.1 * d));
                }
                let q = (x - end.0, y - end.1);
                let s2 = q.0 * dir2.0 + q.1 * dir2.1;
                let d2 = q.0 * nrm2.0 + q.1 * nrm2.1;
                if s2 < 0.0 {
                    return None;
                }
                Some((a.0 + dir.0 * (l + s2) + n2.0 * d2, a.1 + dir.1 * (l + s2) + n2.1 * d2))
            });
        }
        "blobbylize" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let mut hgt: Vec<u8> = pm.data().chunks_exact(4).map(|px| ((luma(px[0] as f32, px[1] as f32, px[2] as f32) * 0.5 + px[3] as f32 * 0.5).min(255.0)) as u8).collect();
            blur_mask(&mut hgt, w, h, (ev.f(p, "softness") * s / 2.0).max(0.5));
            let cut = ev.f(p, "cutAway");
            let light = ev.f(p, "light");
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let refr = ev.f(p, "refraction") * s;
            let src = pm.data().to_vec();
            let g = |x: i32, y: i32| hgt[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize] as f32 / 255.0;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w as i32 {
                    let hv = g(x, y);
                    let m = smoothstep(cut, cut + 0.08, hv);
                    let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                    if m <= 0.0 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let (gx, gy) = ((g(x + 1, y) - g(x - 1, y)) * 6.0, (g(x, y + 1) - g(x, y - 1)) * 6.0);
                    let c = unpm(sample(&src, w as i32, h as i32, x as f32 + 0.5 - gx * refr, y as f32 + 0.5 - gy * refr));
                    let nd = -(gx * cs + gy * sn);
                    let sh = 0.75 + nd * 0.6 * light;
                    let spec = (nd.max(0.0)).powi(12) * light * 1.2;
                    put(o, c[0] * sh + spec, c[1] * sh + spec, c[2] * sh + spec, m);
                }
            });
        }
        "griddler" => {
            let (bx, by, _, _) = layer_box(lb);
            let t = (ev.f(p, "size") * s).max(2.0);
            let (sx, sy) = ((ev.f(p, "scaleX") / 100.0).max(1e-3), (ev.f(p, "scaleY") / 100.0).max(1e-3));
            let (sn, cs) = ev.f(p, "rotation").to_radians().sin_cos();
            let cut = ev.bool(p, "cut");
            remap_out(lb, |x, y| {
                let (i, j) = (((x - bx) / t).floor(), ((y - by) / t).floor());
                let (cxx, cyy) = (bx + (i + 0.5) * t, by + (j + 0.5) * t);
                let (lx, ly) = (x - cxx, y - cyy);
                let (rx, ry) = (lx * cs + ly * sn, -lx * sn + ly * cs);
                let (ux, uy) = (rx / sx, ry / sy);
                if cut && (ux.abs() > t / 2.0 || uy.abs() > t / 2.0) {
                    return None;
                }
                Some((cxx + ux, cyy + uy))
            });
        }
        "ripplepulse" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let lv = ev.f(p, "level") / 100.0;
            if lv <= 0.0 || lv >= 1.0 {
                return true;
            }
            let r = lv * ev.f(p, "reach") * s;
            let wd = (ev.f(p, "width") * s).max(1.0);
            let amp = ev.f(p, "amplitude") * s * (1.0 - lv);
            remap_out(lb, |x, y| {
                let (dx, dy) = (x - ccx, y - ccy);
                let d = (dx * dx + dy * dy).sqrt().max(1e-3);
                let u = (d - r) / wd;
                let off = amp * (-u * u * 2.0).exp() * (u * PI).sin();
                Some((x + dx / d * off, y + dy / d * off))
            });
        }
        "slant" => {
            let (_, by, _, bh) = layer_box(lb);
            let tn = ev.f(p, "slant").to_radians().tan();
            let fy = by + ev.f(p, "floor") * bh;
            remap_frame(lb, cx, |x, y| Some((x + (y - fy) * tn, y)));
        }
        "smear" => {
            let (f, t) = (ev.vec(p, "from"), ev.vec(p, "to"));
            let (f, t) = ((f.0 as f32 * s, f.1 as f32 * s), (t.0 as f32 * s, t.1 as f32 * s));
            let reach = ev.f(p, "reach") / 100.0;
            let r = (ev.f(p, "radius") * s).max(1.0);
            let d = ((t.0 - f.0) * reach, (t.1 - f.1) * reach);
            remap_frame(lb, cx, |x, y| {
                // distance to the smear segment
                let (vx, vy) = (d.0, d.1);
                let ll = (vx * vx + vy * vy).max(1e-6);
                let k = (((x - f.0) * vx + (y - f.1) * vy) / ll).clamp(0.0, 1.0);
                let (qx, qy) = (f.0 + vx * k, f.1 + vy * k);
                let dist = ((x - qx).powi(2) + (y - qy).powi(2)).sqrt() / r;
                let wgt = if dist < 1.0 { (1.0 - dist * dist).powi(2) } else { 0.0 };
                Some((x - vx * wgt * k.max(0.15), y - vy * wgt * k.max(0.15)))
            });
        }
        "liquify" => {
            let k = ev.f(p, "amount") / 100.0;
            if k.abs() < 1e-4 {
                return true;
            }
            let evo = ev.f(p, "evolution");
            struct Op {
                kind: String,
                c: (f32, f32),
                v: (f32, f32),
                r: f32,
            }
            let mut ops = vec![];
            for st in ev.str(p, "strokes").split(';') {
                let t: Vec<&str> = st.split_whitespace().collect();
                if t.len() < 3 {
                    continue;
                }
                let pt = |q: &str| q.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()? * s, b.trim().parse::<f32>().ok()? * s)));
                let Some(c) = pt(t[1]) else { continue };
                let (v, r) = match (t.get(2).and_then(|q| pt(q)), t.get(3).and_then(|q| q.parse::<f32>().ok())) {
                    (Some(v), Some(r)) if t[2].contains(',') => (v, r * s),
                    _ => {
                        let a = t[2].parse::<f32>().unwrap_or(0.0);
                        (( a, 0.0), t.get(3).and_then(|q| q.parse::<f32>().ok()).unwrap_or(100.0) * s)
                    }
                };
                ops.push(Op { kind: t[0].to_ascii_lowercase(), c, v, r: r.max(1.0) });
            }
            if ops.is_empty() {
                return true;
            }
            let fall = |d: f32, r: f32| { let t = d / r; if t < 1.0 { (1.0 - t * t).powi(2) } else { 0.0 } };
            remap_frame(lb, cx, |x, y| {
                let (mut sx, mut sy) = (x, y);
                for o in ops.iter().rev() {
                    let (dx, dy) = (sx - o.c.0, sy - o.c.1);
                    let d = (dx * dx + dy * dy).sqrt();
                    match o.kind.as_str() {
                        "push" | "warp" | "forward" => {
                            let w = fall(((sx - o.c.0 - o.v.0 * k).powi(2) + (sy - o.c.1 - o.v.1 * k).powi(2)).sqrt(), o.r);
                            sx -= o.v.0 * k * w;
                            sy -= o.v.1 * k * w;
                        }
                        "shift" => {
                            let w = fall(d, o.r);
                            sx -= -o.v.1 * k * w;
                            sy -= o.v.0 * k * w;
                        }
                        "twirl" | "twirlcw" | "twirlccw" => {
                            let w = fall(d, o.r);
                            let ang = -o.v.0.to_radians() * k * w * if o.kind == "twirlccw" { -1.0 } else { 1.0 };
                            let (sn, cs) = ang.sin_cos();
                            sx = o.c.0 + dx * cs - dy * sn;
                            sy = o.c.1 + dx * sn + dy * cs;
                        }
                        "pucker" | "bloat" => {
                            let w = fall(d, o.r);
                            let a = o.v.0 / 100.0 * k * w * if o.kind == "pucker" { 1.0 } else { -1.0 };
                            sx = o.c.0 + dx * (1.0 + a);
                            sy = o.c.1 + dy * (1.0 + a);
                        }
                        "turbulence" | "turb" => {
                            let w = fall(d, o.r);
                            let a = o.v.0 / 100.0 * k * w * o.r * 0.3;
                            let (nx, ny) = (fbm(sx / o.r * 3.0, sy / o.r * 3.0, evo, 2.0, Kind::Smooth, 7) - 0.5, fbm(sx / o.r * 3.0 + 17.0, sy / o.r * 3.0 - 9.0, evo, 2.0, Kind::Smooth, 7) - 0.5);
                            sx += nx * a * 2.0;
                            sy += ny * a * 2.0;
                        }
                        "reflect" | "reflection" => {
                            if fall(d, o.r) > 0.0 {
                                let (sn, cs) = o.v.0.to_radians().sin_cos();
                                let along = dx * cs + dy * sn;
                                let perp = -dx * sn + dy * cs;
                                if perp > 0.0 {
                                    sx = o.c.0 + along * cs + perp * sn;
                                    sy = o.c.1 + along * sn - perp * cs;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Some((sx, sy))
            });
        }
        "rollingshutter" => {
            let (_, by, _, bh) = layer_box(lb);
            let (vx, vy) = (ev.f(p, "speedX") * s, ev.f(p, "speedY") * s);
            let scan = ev.f(p, "scan");
            if (vx.abs() + vy.abs()) * scan < 0.01 {
                return true;
            }
            remap_out(lb, |x, y| {
                let k = ((y - by) / bh.max(1.0) - 0.5) * scan;
                Some((x + vx * k, y + vy * k))
            });
        }
        "upscale" => {
            let k = (ev.f(p, "scale") / 100.0).max(1.0);
            let (bx, by, bw, bh) = layer_box(lb);
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            let nr = ev.f(p, "noise");
            if nr > 0.01 {
                blur_pixmap(lb.pm.make_mut(), nr * 1.2, 0);
            }
            remap_frame(lb, cx, |x, y| Some((ccx + (x - ccx) / k, ccy + (y - ccy) / k)));
            let det = ev.f(p, "detail");
            if det > 0.01 {
                let pm = lb.pm.make_mut();
                let mut bl = pm.clone();
                blur_pixmap(&mut bl, 1.2 * k.sqrt(), 0);
                let b = bl.data();
                pm.data_mut().par_chunks_mut(4).enumerate().for_each(|(i, o)| {
                    for q in 0..3 {
                        let v = o[q] as f32 + (o[q] as f32 - b[i * 4 + q] as f32) * det;
                        o[q] = v.round().clamp(0.0, o[3] as f32) as u8;
                    }
                });
            }
        }
        "basic3d" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (sw, tl) = (ev.f(p, "swivel").to_radians(), ev.f(p, "tilt").to_radians());
            if sw.abs() < 1e-5 && tl.abs() < 1e-5 && ev.f(p, "distance").abs() < 0.01 {
                return true;
            }
            let glint = ev.bool(p, "glint");
            let f = bw.max(bh) * 1.4;
            let dist = ev.f(p, "distance") * s;
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            // plane basis: R = Rx(tilt) * Ry(swivel)
            let (sy_, cy_) = sw.sin_cos();
            let (sx_, cx_) = tl.sin_cos();
            let ux = (cy_, 0.0, -sy_);
            let uy = (sy_ * sx_, cx_, cy_ * sx_);
            let nn = (sy_ * cx_, -sx_, cy_ * cx_);
            let shade = 0.65 + 0.35 * nn.2.abs();
            let spec = if glint { (nn.0 * 0.4 - nn.1 * 0.4 + nn.2 * 0.8).max(0.0).powi(30) } else { 0.0 };
            to_frame(lb, cx);
            let (ox, oy) = (lb.x, lb.y);
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w as usize {
                    let (qx, qy) = ((xx as i32 + ox) as f32 + 0.5 - ccx, (yy as i32 + oy) as f32 + 0.5 - ccy);
                    let d = (qx, qy, f);
                    let den = nn.0 * d.0 + nn.1 * d.1 + nn.2 * d.2;
                    let o = &mut row[xx * 4..xx * 4 + 4];
                    if den.abs() < 1e-5 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let e = (0.0, 0.0, -f);
                    let t = (nn.0 * (0.0 - e.0) + nn.1 * (0.0 - e.1) + nn.2 * (dist - e.2)) / den;
                    if t <= 0.0 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let hit = (e.0 + d.0 * t, e.1 + d.1 * t, e.2 + d.2 * t - dist);
                    let u = hit.0 * ux.0 + hit.1 * ux.1 + hit.2 * ux.2;
                    let v = hit.0 * uy.0 + hit.1 * uy.1 + hit.2 * uy.2;
                    let sp = sample(&src, w, h, ccx + u - ox as f32, ccy + v - oy as f32);
                    let c = unpm(sp);
                    let k = shade;
                    let vv = [c[0] * k + spec, c[1] * k + spec, c[2] * k + spec];
                    put(o, vv[0], vv[1], vv[2], c[3]);
                }
            });
        }
        "environment" => {
            let env = layer_param(cx, ev, p, "map");
            let amt = ev.f(p, "amount");
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let mut lum: Vec<u8> = pm.data().chunks_exact(4).map(|px| luma(px[0] as f32, px[1] as f32, px[2] as f32) as u8).collect();
            blur_mask(&mut lum, w, h, (ev.f(p, "bump") * s / 2.0).max(0.5));
            let g = |x: i32, y: i32| lum[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize] as f32 / 255.0;
            let (fw, fh) = (cx.out_w as f32, cx.out_h as f32);
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w as i32 {
                    let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let (nx, ny) = ((g(x + 1, y) - g(x - 1, y)) * 8.0, (g(x, y + 1) - g(x, y - 1)) * 8.0);
                    let e = match &env {
                        Some(el) => {
                            let (ex, ey) = ((0.5 + nx * 0.5).clamp(0.0, 1.0) * fw, (0.5 + ny * 0.5).clamp(0.0, 1.0) * fh);
                            at(el, ex as i32, ey as i32)
                        }
                        None => {
                            let v = (0.5 + ny * 0.8).clamp(0.0, 1.0);
                            let l = if v < 0.48 { 0.85 - v * 0.6 } else if v < 0.52 { 1.0 } else { 0.25 * (1.0 - v) };
                            [l, l, l * 1.05, 1.0]
                        }
                    };
                    let c = straight(o);
                    put(o, c[0] + (e[0] - c[0]) * amt, c[1] + (e[1] - c[1]) * amt, c[2] + (e[2] - c[2]) * amt, c[3]);
                }
            });
        }
        // ---------------------------------------------------------- keying & matte
        "diffkey" => {
            let kc = ev.color(p, "color");
            let (bk, wh, gm) = (ev.f(p, "black"), ev.f(p, "white").max(ev.f(p, "black") + 1e-3), ev.f(p, "gamma"));
            let view = ev.str(p, "view");
            let ch = if kc.g >= kc.b && kc.g >= kc.r { 1 } else if kc.b >= kc.r { 2 } else { 0 };
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let others = (0..3).filter(|q| *q != ch).map(|q| c[q]).fold(0.0f32, f32::max);
                let diff = c[ch] - others;
                let m = (1.0 - ((diff - bk) / (wh - bk)).clamp(0.0, 1.0)).powf(1.0 / gm.max(0.1));
                if view == "matte" {
                    return [m, m, m, 1.0];
                }
                // spill: hold the key channel down to the others
                let mut o = c;
                o[ch] = o[ch].min(others + 0.02);
                [o[0], o[1], o[2], c[3] * m]
            });
        }
        "differencematte" => {
            let Some(plate) = layer_param(cx, ev, p, "plate") else { return true };
            let (tol, soft) = (ev.f(p, "tolerance"), ev.f(p, "soft"));
            let bl = ev.f(p, "blur") * s;
            let mut a = lb.pm.get().clone();
            if bl > 0.3 {
                blur_pixmap(&mut a, bl, 0);
            }
            let w = a.width() as usize;
            let ad = a.data().to_vec();
            matte_by(lb, |x, y, _| {
                let (lx, ly) = (x as i32 - ox, y as i32 - oy);
                let i = (ly as usize * w + lx as usize) * 4;
                let c = straight(&ad[i..i + 4]);
                let q = at(&plate, x as i32, y as i32);
                let d = ((c[0] - q[0]).powi(2) + (c[1] - q[1]).powi(2) + (c[2] - q[2]).powi(2)).sqrt() / 1.732;
                smoothstep(tol, tol + soft.max(1e-3), d)
            });
        }
        "wireremoval" => {
            let (a, b) = (ev.vec(p, "a"), ev.vec(p, "b"));
            let (a, b) = ((a.0 as f32 * s, a.1 as f32 * s), (b.0 as f32 * s, b.1 as f32 * s));
            let th = (ev.f(p, "thickness") * s).max(0.5);
            let slope = ev.f(p, "slope");
            let (vx, vy) = (b.0 - a.0, b.1 - a.1);
            let ll = (vx * vx + vy * vy).sqrt().max(1e-3);
            let nrm = (-vy / ll, vx / ll);
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (gx, gy) = ((x as i32 + ox) as f32 + 0.5, (y as i32 + oy) as f32 + 0.5);
                    let k = ((gx - a.0) * vx + (gy - a.1) * vy) / (ll * ll);
                    if !(0.0..=1.0).contains(&k) {
                        continue;
                    }
                    let d = (gx - a.0) * nrm.0 + (gy - a.1) * nrm.1;
                    let half = th / 2.0 * (1.0 + slope);
                    if d.abs() > half {
                        continue;
                    }
                    let m = 1.0 - smoothstep(th / 2.0, half + 1e-3, d.abs());
                    let off = half + 1.5;
                    let s1 = sample(&src, w, h, gx - nrm.0 * (d + off) - ox as f32 + nrm.0 * d, gy - nrm.1 * (d + off) - oy as f32 + nrm.1 * d);
                    let s2 = sample(&src, w, h, gx + nrm.0 * (off - d) - ox as f32 + nrm.0 * d, gy + nrm.1 * (off - d) - oy as f32 + nrm.1 * d);
                    let t = (d + half) / (2.0 * half);
                    let o = &mut row[x * 4..x * 4 + 4];
                    for q in 0..4 {
                        let fill = s1[q] * (1.0 - t) + s2[q] * t;
                        o[q] = (o[q] as f32 * (1.0 - m) + fill * m).round().clamp(0.0, 255.0) as u8;
                    }
                    for q in 0..3 {
                        o[q] = o[q].min(o[3]);
                    }
                }
            });
        }
        "refinematte" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let mut a: Vec<u8> = pm.data().chunks_exact(4).map(|px| px[3]).collect();
            let sm = ev.f(p, "smooth") * s / 2.0;
            if sm > 0.3 {
                blur_mask(&mut a, w, h, sm);
            }
            let ch = (ev.f(p, "choke") * s).round() as i32;
            if ch != 0 {
                a = super::fx_ae::minmax_plane(&a, w, h, ch.unsigned_abs() as usize, ch < 0);
            }
            let ft = ev.f(p, "feather") * s / 2.0;
            if ft > 0.3 {
                blur_mask(&mut a, w, h, ft);
            }
            let ct = ev.f(p, "contrast");
            let dec = ev.f(p, "decontaminate");
            // interior color: the color of opaque neighbours, for edge decontamination
            let mut interior = pm.clone();
            if dec > 0.0 {
                let d = interior.data_mut();
                for px in d.chunks_exact_mut(4) {
                    if px[3] < 250 {
                        px.copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
                blur_pixmap(&mut interior, 3.0 * s.max(0.5), 0);
            }
            let inter = interior.data().to_vec();
            pm.data_mut().par_chunks_mut(4).enumerate().for_each(|(i, px)| {
                let mut av = a[i] as f32 / 255.0;
                if ct > 0.0 {
                    av = ((av - 0.5) * (1.0 + ct * 6.0) + 0.5).clamp(0.0, 1.0);
                }
                let mut c = straight(px);
                if dec > 0.0 && c[3] > 0.0 && c[3] < 0.98 {
                    let q = unpm([inter[i * 4] as f32, inter[i * 4 + 1] as f32, inter[i * 4 + 2] as f32, inter[i * 4 + 3] as f32]);
                    if q[3] > 0.0 {
                        let k = dec * (1.0 - c[3]);
                        for z in 0..3 {
                            c[z] += (q[z] - c[z]) * k;
                        }
                    }
                }
                if c[3] <= 0.0 && av > 0.0 {
                    let q = unpm([inter[i * 4] as f32, inter[i * 4 + 1] as f32, inter[i * 4 + 2] as f32, inter[i * 4 + 3] as f32]);
                    c = [q[0], q[1], q[2], 0.0];
                }
                put(px, c[0], c[1], c[2], av);
            });
        }
        "rotobrush" => roto(ev, p, lb, s),
        "matchgrain" => {
            let Some(src) = layer_param(cx, ev, p, "from") else { return true };
            let (sw, sh) = (src.w() as usize, src.h() as usize);
            let d = src.pm.get().data();
            let (mut acc, mut n) = (0.0f32, 0.0f32);
            for y in (1..sh.saturating_sub(1)).step_by(2) {
                for x in (1..sw.saturating_sub(1)).step_by(2) {
                    let i = (y * sw + x) * 4;
                    if d[i + 3] < 250 {
                        continue;
                    }
                    let c = luma(d[i] as f32, d[i + 1] as f32, d[i + 2] as f32);
                    let nb = (luma(d[i + 4] as f32, d[i + 5] as f32, d[i + 6] as f32) + luma(d[i - 4] as f32, d[i - 3] as f32, d[i - 2] as f32)) * 0.5;
                    let dv = (c - nb).abs();
                    if dv < 24.0 {
                        acc += dv;
                        n += 1.0;
                    }
                }
            }
            if n < 10.0 {
                return true;
            }
            let amt = acc / n / 255.0 * ev.f(p, "intensity") * 1.6;
            let size = ev.f(p, "size").max(0.5) * s;
            let seed = cx.frame as u64 ^ 0x9a1;
            map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
                let (gx, gy) = ((x / size) as u32, (y / size) as u32);
                let nv = (hash2(gx, gy, seed) & 0xffff) as f32 / 65535.0 - 0.5;
                [c[0] + nv * amt * 2.0, c[1] + nv * amt * 2.0, c[2] + nv * amt * 2.0, c[3]]
            });
        }
        // ---------------------------------------------------------- stylize
        "burnfilm" => {
            let b = ev.f(p, "burn") / 100.0;
            if b <= 0.0 {
                return true;
            }
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let sc = (ev.f(p, "scale") * s).max(1.0);
            let edge = ev.f(p, "edge");
            let col = ev.color(p, "color");
            let reach = ((cx.out_w * cx.out_w + cx.out_h * cx.out_h) as f32).sqrt();
            map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
                let d = ((x - ccx).powi(2) + (y - ccy).powi(2)).sqrt() / reach;
                let n = fbm(x / sc, y / sc, 3.1, 4.0, Kind::Turbulent, 31);
                let v = d * 0.55 + n * 0.45;
                let th = b * 1.05;
                if v < th - edge {
                    return [0.0, 0.0, 0.0, 0.0];
                }
                if v < th {
                    let k = (v - (th - edge)) / edge.max(1e-4);
                    let glow = 1.0 - k;
                    return [col.r * glow + c[0] * k * 0.2, col.g * glow * 0.8 + c[1] * k * 0.2, col.b * glow * 0.4, c[3]];
                }
                if v < th + edge * 2.0 {
                    let k = (v - th) / (edge * 2.0).max(1e-4);
                    return [c[0] * (0.25 + 0.75 * k), c[1] * (0.2 + 0.8 * k), c[2] * (0.15 + 0.85 * k), c[3]];
                }
                c
            });
        }
        "coloremboss" => {
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let r = ev.f(p, "relief") * s;
            let ct = ev.f(p, "contrast");
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let a = unpm(sample(&src, w, h, x as f32 + 0.5 + cs * r, y as f32 + 0.5 + sn * r));
                    let b = unpm(sample(&src, w, h, x as f32 + 0.5 - cs * r, y as f32 + 0.5 - sn * r));
                    let c = straight(o);
                    let v: Vec<f32> = (0..3).map(|q| c[q] + (b[q] - a[q]) * ct).collect();
                    put(o, v[0], v[1], v[2], c[3]);
                }
            });
        }
        "smoothie" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (f, t) = (ev.vec(p, "from"), ev.vec(p, "to"));
            let n = 256;
            let ramp: Vec<[f32; 4]> = (0..n)
                .map(|i| {
                    let k = i as f32 / (n - 1) as f32;
                    let (x, y) = (bx + (f.0 as f32 + (t.0 - f.0) as f32 * k) * bw, by + (f.1 as f32 + (t.1 - f.1) as f32 * k) * bh);
                    at(lb, x as i32, y as i32)
                })
                .collect();
            let by_ = ev.str(p, "by");
            let ph = ev.f(p, "phase") / 360.0;
            let amt = ev.f(p, "amount");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let v = match by_.as_str() {
                    "hue" => rgb_to_hsl(c[0], c[1], c[2]).0,
                    "red" => c[0],
                    "green" => c[1],
                    "blue" => c[2],
                    "alpha" => c[3],
                    _ => lum4(c),
                };
                let idx = (((v + ph).rem_euclid(1.0)) * (n - 1) as f32) as usize;
                let m = ramp[idx.min(n - 1)];
                [c[0] + (m[0] - c[0]) * amt, c[1] + (m[1] - c[1]) * amt, c[2] + (m[2] - c[2]) * amt, c[3]]
            });
        }
        "repetile" => {
            let (l, r, u, d) = (ev.f(p, "left") * s, ev.f(p, "right") * s, ev.f(p, "up") * s, ev.f(p, "down") * s);
            if l + r + u + d < 0.5 {
                return true;
            }
            let (bx, by, bw, bh) = layer_box(lb);
            let tiling = ev.str(p, "tiling");
            let nr = IRect { x: (bx - l).floor() as i32, y: (by - u).floor() as i32, w: (bw + l + r).ceil() as i32, h: (bh + u + d).ceil() as i32 };
            lb.expand_to(lb.rect().union(&nr));
            remap_out(lb, |x, y| {
                let (u0, v0) = (x - bx, y - by);
                let row = (v0 / bh).floor();
                let col = (u0 / bw).floor();
                let mut uu = u0 - col * bw;
                let mut vv = v0 - row * bh;
                match tiling.as_str() {
                    "unfold" => {
                        if (col as i32).rem_euclid(2) == 1 {
                            uu = bw - uu;
                        }
                        if (row as i32).rem_euclid(2) == 1 {
                            vv = bh - vv;
                        }
                    }
                    "brick" => {
                        if (row as i32).rem_euclid(2) == 1 {
                            uu = (u0 + bw / 2.0).rem_euclid(bw);
                        }
                    }
                    _ => {}
                }
                Some((bx + uu.clamp(0.0, bw - 0.01), by + vv.clamp(0.0, bh - 0.01)))
            });
        }
        "texturize" => {
            let Some(tex) = layer_param(cx, ev, p, "map") else { return true };
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let ct = ev.f(p, "contrast");
            let place = ev.str(p, "placement");
            let tr = tex.rect();
            let tl = |x: f32, y: f32| -> f32 {
                let (mut tx, mut ty) = (x, y);
                if place == "tile" && tr.w > 0 && tr.h > 0 {
                    tx = tr.x as f32 + (x - tr.x as f32).rem_euclid(tr.w as f32);
                    ty = tr.y as f32 + (y - tr.y as f32).rem_euclid(tr.h as f32);
                }
                lum4(at(&tex, tx as i32, ty as i32))
            };
            map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
                let g = (tl(x + cs, y + sn) - tl(x - cs, y - sn)) * ct;
                [c[0] + g, c[1] + g, c[2] + g, c[3]]
            });
        }
        // ---------------------------------------------------------- transitions
        "glasswipe" => {
            let pr = ev.f(p, "completion") / 100.0;
            if pr <= 0.0 {
                return true;
            }
            let soft = ev.f(p, "soft").max(0.01);
            let disp = ev.f(p, "displace") * s;
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            let lum = |x: i32, y: i32| {
                let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
                let i = ((y * w + x) * 4) as usize;
                let a = src[i + 3] as f32;
                if a > 0.0 { luma(src[i] as f32, src[i + 1] as f32, src[i + 2] as f32) / a } else { 0.0 }
            };
            let th = -soft / 2.0 + pr * (1.0 + soft);
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w {
                    let l = lum(x, y);
                    let m = smoothstep(th - soft / 2.0, th + soft / 2.0, l);
                    let edge = 1.0 - (2.0 * m - 1.0).abs();
                    let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                    if m <= 0.0 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let (gx, gy) = (lum(x + 1, y) - lum(x - 1, y), lum(x, y + 1) - lum(x, y - 1));
                    let sp = sample(&src, w, h, x as f32 + 0.5 + gx * disp * edge * 4.0, y as f32 + 0.5 + gy * disp * edge * 4.0);
                    for q in 0..4 {
                        o[q] = (sp[q] * m).round().clamp(0.0, 255.0) as u8;
                    }
                    for q in 0..3 {
                        o[q] = o[q].min(o[3]);
                    }
                }
            });
        }
        "radialscalewipe" => {
            let pr = ev.f(p, "completion") / 100.0;
            if pr <= 0.0 {
                return true;
            }
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let rev = ev.bool(p, "reverse");
            let maxr = ((cx.out_w * cx.out_w + cx.out_h * cx.out_h) as f32).sqrt();
            let r = pr * maxr;
            let rim = (maxr * 0.06).max(4.0);
            remap_out(lb, |x, y| {
                let (dx, dy) = (x - ccx, y - ccy);
                let d = (dx * dx + dy * dy).sqrt().max(1e-3);
                let inside = d < r;
                if inside != rev {
                    return None;
                }
                let u = ((d - r).abs() / rim).min(1.0);
                let k = 1.0 - (1.0 - u) * 0.5;
                Some((ccx + dx * k, ccy + dy * k))
            });
        }
        "scalewipe" => {
            let pr = ev.f(p, "completion") / 100.0;
            if pr <= 0.0 {
                return true;
            }
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let (sn, cs) = ev.f(p, "direction").to_radians().sin_cos();
            let reach = ((cx.out_w * cx.out_w + cx.out_h * cx.out_h) as f32).sqrt();
            let front = (pr * 2.0 - 1.0) * reach;
            remap_out(lb, |x, y| {
                let along = (x - ccx) * cs + (y - ccy) * sn;
                if along < front {
                    return None;
                }
                let dd = along - front;
                let stretch = 1.0 + pr * 8.0 / (1.0 + dd / (reach * 0.1));
                let src_along = front + dd / stretch;
                let delta = src_along - along;
                Some((x + cs * delta, y + sn * delta))
            });
        }
        "twister" => {
            let pr = ev.f(p, "completion") / 100.0;
            if pr <= 0.0 {
                return true;
            }
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let (sn, cs) = ev.f(p, "axis").to_radians().sin_cos();
            let back = ev.color(p, "backside");
            let shading = ev.bool(p, "shading");
            let (_, _, bw, bh) = layer_box(lb);
            let len = bw.max(bh);
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let src = pm.data().to_vec();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (gx, gy) = ((x as i32 + ox) as f32 + 0.5 - ccx, (y as i32 + oy) as f32 + 0.5 - ccy);
                    let along = gx * cs + gy * sn;
                    let across = -gx * sn + gy * cs;
                    let ang = PI * (pr * 2.0 - along / len * 0.6 * (1.0 - (pr - 0.5).abs() * 2.0)).clamp(0.0, 1.0);
                    let k = ang.cos();
                    let o = &mut row[x * 4..x * 4 + 4];
                    if k.abs() < 0.02 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let src_across = across / k;
                    let (sx, sy) = (along * cs - src_across * sn + ccx - ox as f32, along * sn + src_across * cs + ccy - oy as f32);
                    let sp = unpm(sample(&src, w, h, sx, sy));
                    if sp[3] <= 0.0 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let sh = if shading { 0.4 + 0.6 * k.abs() } else { 1.0 };
                    if k < 0.0 {
                        put(o, back.r * sh, back.g * sh, back.b * sh, sp[3]);
                    } else {
                        put(o, sp[0] * sh, sp[1] * sh, sp[2] * sh, sp[3]);
                    }
                }
            });
        }
        "warpomatic" => {
            let pr = ev.f(p, "completion") / 100.0;
            if pr <= 0.0 {
                return true;
            }
            let wa = ev.f(p, "warp") * s * pr;
            let sc = (ev.f(p, "smoothness") * s).max(1.0);
            let soft = ev.f(p, "soft").max(0.01);
            remap_out(lb, |x, y| {
                let n1 = fbm(x / sc, y / sc, pr * 2.0, 3.0, Kind::Smooth, 5) - 0.5;
                let n2 = fbm(x / sc + 41.0, y / sc - 7.0, pr * 2.0, 3.0, Kind::Smooth, 5) - 0.5;
                Some((x + n1 * wa * 2.0, y + n2 * wa * 2.0))
            });
            let th = -soft / 2.0 + pr * (1.0 + soft);
            matte_by(lb, |x, y, _| 1.0 - smoothstep(th - soft / 2.0, th + soft / 2.0, fbm(x / sc, y / sc, 9.0, 3.0, Kind::Smooth, 77)));
        }
        // ---------------------------------------------------------- immersive (equirectangular)
        "vrconverter" | "vrrotate" | "vrplane" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (pan, tilt, roll) = (ev.f(p, "pan").to_radians(), ev.f(p, "tilt").to_radians(), if name == "vrplane" { 0.0 } else { ev.f(p, "roll").to_radians() });
            let rot = move |v: [f32; 3]| -> [f32; 3] {
                // roll (z), tilt (x), pan (y)
                let (sr, cr) = roll.sin_cos();
                let v = [v[0] * cr - v[1] * sr, v[0] * sr + v[1] * cr, v[2]];
                let (st, ct) = tilt.sin_cos();
                let v = [v[0], v[1] * ct - v[2] * st, v[1] * st + v[2] * ct];
                let (sp, cp) = pan.sin_cos();
                [v[0] * cp + v[2] * sp, v[1], -v[0] * sp + v[2] * cp]
            };
            let to_eq = move |d: [f32; 3]| -> (f32, f32) {
                let lon = d[0].atan2(d[2]);
                let lat = (-d[1]).clamp(-1.0, 1.0).asin();
                (bx + (lon / (2.0 * PI) + 0.5) * bw, by + (0.5 - lat / PI) * bh)
            };
            match name {
                "vrconverter" => {
                    let f = (bw / 2.0).min(bh) / (ev.f(p, "fov").to_radians() / 2.0).tan().max(1e-3) * 0.5 * 2.0;
                    let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
                    let wrap = |x: f32| bx + (x - bx).rem_euclid(bw);
                    remap_out(lb, |x, y| {
                        let d = [(x - ccx) / f, (y - ccy) / f, 1.0];
                        let n = (d[0] * d[0] + d[1] * d[1] + 1.0).sqrt();
                        let (ex, ey) = to_eq(rot([d[0] / n, d[1] / n, 1.0 / n]));
                        Some((wrap(ex), ey.clamp(by, by + bh - 0.5)))
                    });
                }
                "vrrotate" => {
                    let wrap = |x: f32| bx + (x - bx).rem_euclid(bw);
                    remap_out(lb, |x, y| {
                        let lon = ((x - bx) / bw - 0.5) * 2.0 * PI;
                        let lat = (0.5 - (y - by) / bh) * PI;
                        let d = [lat.cos() * lon.sin(), -lat.sin(), lat.cos() * lon.cos()];
                        let (ex, ey) = to_eq(rot(d));
                        Some((wrap(ex), ey.clamp(by, by + bh - 0.5)))
                    });
                }
                _ => {
                    // the flat layer placed on a 360 frame (the comp's frame is the equirect canvas)
                    let (fw, fh) = (cx.out_w as f32, cx.out_h as f32);
                    let fov = ev.f(p, "fov").to_radians();
                    let half = (fov / 2.0).tan();
                    let aspect = bh / bw.max(1.0);
                    let inv = move |d: [f32; 3]| -> [f32; 3] {
                        let (sp, cp) = pan.sin_cos();
                        let v = [d[0] * cp - d[2] * sp, d[1], d[0] * sp + d[2] * cp];
                        let (st, ct) = tilt.sin_cos();
                        [v[0], v[1] * ct + v[2] * st, -v[1] * st + v[2] * ct]
                    };
                    to_frame(lb, cx);
                    let (lx, ly) = (lb.x as f32, lb.y as f32);
                    let src = lb.pm.get().clone();
                    let (sw, sh) = (src.width() as i32, src.height() as i32);
                    let sd = src.data().to_vec();
                    let w = sw as usize;
                    lb.pm.make_mut().data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(yy, row)| {
                        for xx in 0..w {
                            let (gx, gy) = (xx as f32 + lx + 0.5, yy as f32 + ly + 0.5);
                            let lon = (gx / fw - 0.5) * 2.0 * PI;
                            let lat = (0.5 - gy / fh) * PI;
                            let d = inv([lat.cos() * lon.sin(), -lat.sin(), lat.cos() * lon.cos()]);
                            let o = &mut row[xx * 4..xx * 4 + 4];
                            if d[2] <= 0.01 {
                                o.copy_from_slice(&[0, 0, 0, 0]);
                                continue;
                            }
                            let (u, v) = (d[0] / d[2] / half, d[1] / d[2] / half / aspect.max(1e-3));
                            if u.abs() > 1.0 || v.abs() > 1.0 {
                                o.copy_from_slice(&[0, 0, 0, 0]);
                                continue;
                            }
                            let (sx, sy) = (bx + (u * 0.5 + 0.5) * bw - lx, by + (v * 0.5 + 0.5) * bh - ly);
                            let sp = sample(&sd, sw, sh, sx, sy);
                            for q in 0..4 {
                                o[q] = sp[q].round().clamp(0.0, 255.0) as u8;
                            }
                            for q in 0..3 {
                                o[q] = o[q].min(o[3]);
                            }
                        }
                    });
                }
            }
        }
        _ => return false,
    }
    true
}

fn lerp4(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, a[3] + (b[3] - a[3]) * k]
}

/// Like `map_px`, but also visits transparent pixels (effects that bring in another layer).
fn map_any(lb: &mut LayerBuf, f: impl Fn(f32, f32, [f32; 4]) -> [f32; 4] + Sync) {
    let w = lb.w() as usize;
    lb.pm.make_mut().data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let px = &mut row[x * 4..x * 4 + 4];
            let c = f(x as f32, y as f32, straight(px));
            put(px, c[0], c[1], c[2], c[3]);
        }
    });
}

/// One color standing for a whole layer (Color Link).
fn sample_stat(lb: &LayerBuf, how: &str) -> [f32; 3] {
    let d = lb.pm.get().data();
    let cols: Vec<[f32; 4]> = d.chunks_exact(4).step_by(3).map(straight).filter(|c| c[3] > 0.05).collect();
    if cols.is_empty() {
        return [0.5; 3];
    }
    match how {
        "brightest" => cols.iter().max_by(|a, b| lum4(**a).partial_cmp(&lum4(**b)).unwrap()).map(|c| [c[0], c[1], c[2]]).unwrap(),
        "darkest" => cols.iter().min_by(|a, b| lum4(**a).partial_cmp(&lum4(**b)).unwrap()).map(|c| [c[0], c[1], c[2]]).unwrap(),
        "maxrgb" => [0, 1, 2].map(|q| cols.iter().map(|c| c[q]).fold(0.0, f32::max)),
        "minrgb" => [0, 1, 2].map(|q| cols.iter().map(|c| c[q]).fold(1.0, f32::min)),
        "median" => {
            let mut v = cols.clone();
            v.sort_by(|a, b| lum4(*a).partial_cmp(&lum4(*b)).unwrap());
            let c = v[v.len() / 2];
            [c[0], c[1], c[2]]
        }
        _ => {
            let n = cols.len() as f32;
            [0, 1, 2].map(|q| cols.iter().map(|c| c[q] * c[3]).sum::<f32>() / cols.iter().map(|c| c[3]).sum::<f32>().max(1e-4) * (n / n))
        }
    }
}
