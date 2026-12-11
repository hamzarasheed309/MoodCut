//! After Effects effects beyond the basics: color correction (Black & White,
//! Color Balance, Colorama, Equalize, Gamma/Pedestal/Gain, Shadow/Highlight,
//! Cineon), channel tools (Set Channels, Minimax, Arithmetic, Unmult, Remove
//! Color Matting, Solid Composite), keys (Color Range, Extract, Linear Color
//! Key), noise (Median, Dust & Scratches, Noise Alpha, Noise HLS, Remove
//! Grain), blurs (Channel, Compound, Vector, Cross), distortions (Spherize,
//! Magnify, Warp styles, Split, Page Turn, Cylinder, Sphere, Tiler, Flo
//! Motion, Puppet pins, Displacement), perspective (3D Glasses, Radial
//! Shadow, Bevel Edges, Spotlight), stylize (Cartoon, Brush Strokes, Roughen
//! Edges, Scatter, Glass, Plastic, Hex Tile, Threshold RGB, Inner Glow,
//! Satin), transitions (Card Wipe, Grid Wipe, Jaws, Light Wipe, Line Sweep,
//! Block Load) and Grow Bounds. Spatial parameters are comp px (scaled to the
//! output); points marked as fractions are fractions of the layer's box.

use super::effects::{hash2, hsl_to_rgb, luma, rgb_to_hsl, smoothstep, FxCtx};
use super::eval::Ev;
use super::noise::{fbm, Kind};
use super::pixel::{self, blur_mask, blur_pixmap, new_pixmap, sample, IRect, LayerBuf};
use crate::model::project::Props;
use crate::model::value::Color;
use rayon::prelude::*;
use resvg::tiny_skia::Pixmap;
use std::f32::consts::PI;

/// Unpremultiplied 0..1 color of a pixel.
#[inline]
pub(crate) fn straight(px: &[u8]) -> [f32; 4] {
    let a = px[3] as f32 / 255.0;
    if a <= 0.0 {
        return [0.0; 4];
    }
    [px[0] as f32 / 255.0 / a, px[1] as f32 / 255.0 / a, px[2] as f32 / 255.0 / a, a]
}

#[inline]
pub(crate) fn put(px: &mut [u8], r: f32, g: f32, b: f32, a: f32) {
    let a = a.clamp(0.0, 1.0);
    px[0] = (r.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u8;
    px[1] = (g.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u8;
    px[2] = (b.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u8;
    px[3] = (a * 255.0 + 0.5) as u8;
}

/// Maps every visible pixel's straight color in parallel; `f` gets (x, y) in output px.
pub(crate) fn map_px(pm: &mut Pixmap, ox: i32, oy: i32, f: impl Fn(f32, f32, [f32; 4]) -> [f32; 4] + Sync) {
    let w = pm.width() as usize;
    pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let gy = (y as i32 + oy) as f32 + 0.5;
        for x in 0..w {
            let px = &mut row[x * 4..x * 4 + 4];
            if px[3] == 0 {
                continue;
            }
            let c = f((x as i32 + ox) as f32 + 0.5, gy, straight(px));
            put(px, c[0], c[1], c[2], c[3]);
        }
    });
}

/// Remaps every pixel: `f` maps an output-px destination to an output-px source.
pub(crate) fn remap_out(lb: &mut LayerBuf, f: impl Fn(f32, f32) -> Option<(f32, f32)> + Sync) {
    let (ox, oy) = (lb.x, lb.y);
    let pm = lb.pm.make_mut();
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let src = pm.data().to_vec();
    pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        let gy = (y as i32 + oy) as f32 + 0.5;
        for x in 0..w as usize {
            let gx = (x as i32 + ox) as f32 + 0.5;
            let o = &mut row[x * 4..x * 4 + 4];
            match f(gx, gy) {
                Some((sx, sy)) => {
                    let s = sample(&src, w, h, sx - ox as f32, sy - oy as f32);
                    for k in 0..4 {
                        o[k] = s[k].round().clamp(0.0, 255.0) as u8;
                    }
                    for k in 0..3 {
                        o[k] = o[k].min(o[3]);
                    }
                }
                None => o.copy_from_slice(&[0, 0, 0, 0]),
            }
        }
    });
}

/// Grows the buffer to the whole frame (effects that draw outside the layer).
pub(crate) fn to_frame(lb: &mut LayerBuf, cx: &FxCtx) {
    let frame = IRect { x: 0, y: 0, w: cx.out_w, h: cx.out_h };
    lb.expand_to(frame.union(&lb.rect()));
}

/// The layer's box in output px (the buffer before any growth): x, y, w, h.
pub(crate) fn layer_box(lb: &LayerBuf) -> (f32, f32, f32, f32) {
    (lb.x as f32, lb.y as f32, lb.w().max(1) as f32, lb.h().max(1) as f32)
}

pub(crate) fn rnd(x: u32, y: u32, seed: u64) -> f32 {
    (hash2(x, y, seed) & 0xffffff) as f32 / 16777216.0
}

/// Separable min / max filter of one 8-bit plane.
pub(crate) fn minmax_plane(p: &[u8], w: usize, h: usize, r: usize, max: bool) -> Vec<u8> {
    if r == 0 {
        return p.to_vec();
    }
    let pick = |a: u8, b: u8| if max { a.max(b) } else { a.min(b) };
    let mut tmp = vec![0u8; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let s = &p[y * w..(y + 1) * w];
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            row[x] = s[a..=b].iter().copied().fold(if max { 0 } else { 255 }, pick);
        }
    });
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            row[x] = (a..=b).map(|yy| tmp[yy * w + x]).fold(if max { 0 } else { 255 }, pick);
        }
    });
    out
}

/// Separable median approximation of one plane (median of rows, then of columns).
fn median_plane(p: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    if r == 0 {
        return p.to_vec();
    }
    let med = |v: &mut Vec<u8>| {
        v.sort_unstable();
        v[v.len() / 2]
    };
    let mut tmp = vec![0u8; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let s = &p[y * w..(y + 1) * w];
        let mut buf = Vec::with_capacity(2 * r + 1);
        for x in 0..w {
            buf.clear();
            buf.extend_from_slice(&s[x.saturating_sub(r)..=(x + r).min(w - 1)]);
            row[x] = med(&mut buf);
        }
    });
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut buf = Vec::with_capacity(2 * r + 1);
        for x in 0..w {
            buf.clear();
            buf.extend((y.saturating_sub(r)..=(y + r).min(h - 1)).map(|yy| tmp[yy * w + x]));
            row[x] = med(&mut buf);
        }
    });
    out
}

fn planes(pm: &Pixmap) -> [Vec<u8>; 4] {
    let d = pm.data();
    let n = d.len() / 4;
    let mut o = [vec![0u8; n], vec![0u8; n], vec![0u8; n], vec![0u8; n]];
    for i in 0..n {
        for c in 0..4 {
            o[c][i] = d[i * 4 + c];
        }
    }
    o
}

fn set_planes(pm: &mut Pixmap, p: &[Vec<u8>; 4]) {
    let d = pm.data_mut();
    for i in 0..d.len() / 4 {
        for c in 0..4 {
            d[i * 4 + c] = p[c][i];
        }
        let a = d[i * 4 + 3];
        for c in 0..3 {
            d[i * 4 + c] = d[i * 4 + c].min(a);
        }
    }
}

/// Weights per hue for Black & White: red, yellow, green, cyan, blue, magenta (0..1).
fn bw_gray(c: [f32; 4], w: [f32; 6]) -> f32 {
    let (r, g, b) = (c[0], c[1], c[2]);
    // sort channels: max, mid, min with their color indices
    let mut v = [(r, 0usize), (g, 2usize), (b, 4usize)];
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mx, mid, mn) = (v[0], v[1], v[2]);
    // the secondary between the two largest primaries (red+green = yellow ...)
    let secondary = match (mx.1, mid.1) {
        (0, 2) | (2, 0) => 1,
        (2, 4) | (4, 2) => 3,
        _ => 5,
    };
    mn.0 + (mid.0 - mn.0) * w[secondary] + (mx.0 - mid.0) * w[mx.1]
}

fn palette(name: &str, c1: Color, c2: Color, c3: Color) -> Vec<[f32; 3]> {
    let hex = |s: &str| {
        let c = Color::parse(s).unwrap_or_default();
        [c.r, c.g, c.b]
    };
    match name {
        "fire" => ["#000000", "#7a0a00", "#ff4a00", "#ffc23a", "#ffffff"].iter().map(|s| hex(s)).collect(),
        "ice" => ["#000814", "#003566", "#1d8fe1", "#9fe7ff", "#ffffff"].iter().map(|s| hex(s)).collect(),
        "golden" => ["#1a0f00", "#6b4300", "#d4a017", "#ffe28a", "#fff8e1"].iter().map(|s| hex(s)).collect(),
        "neon" => ["#ff00a8", "#7a00ff", "#00e5ff", "#00ff8c", "#ff00a8"].iter().map(|s| hex(s)).collect(),
        "thermal" => ["#000000", "#2b0a6b", "#b3168c", "#ff6a00", "#ffe600", "#ffffff"].iter().map(|s| hex(s)).collect(),
        "custom" => vec![[c1.r, c1.g, c1.b], [c2.r, c2.g, c2.b], [c3.r, c3.g, c3.b]],
        _ => ["#ff0000", "#ffff00", "#00ff00", "#00ffff", "#0000ff", "#ff00ff", "#ff0000"].iter().map(|s| hex(s)).collect(),
    }
}

fn pal_at(p: &[[f32; 3]], t: f32) -> [f32; 3] {
    let n = p.len();
    if n == 1 {
        return p[0];
    }
    let f = t.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (f.floor() as usize).min(n - 2);
    let k = f - i as f32;
    [p[i][0] + (p[i + 1][0] - p[i][0]) * k, p[i][1] + (p[i + 1][1] - p[i][1]) * k, p[i][2] + (p[i + 1][2] - p[i][2]) * k]
}

pub(crate) fn channel_of(name: &str, c: [f32; 4]) -> f32 {
    match name {
        "red" => c[0],
        "green" => c[1],
        "blue" => c[2],
        "alpha" => c[3],
        "hue" => rgb_to_hsl(c[0], c[1], c[2]).0,
        "lightness" => rgb_to_hsl(c[0], c[1], c[2]).2,
        "saturation" => rgb_to_hsl(c[0], c[1], c[2]).1,
        "full" => 1.0,
        "off" => 0.0,
        _ => luma(c[0], c[1], c[2]),
    }
}

/// Warp styles on coordinates relative to the layer box center (-1..1 each way).
fn warp_style(style: &str, u: f32, v: f32, bend: f32, hd: f32, vd: f32) -> (f32, f32) {
    // inverse mappings: where a destination point reads from
    let (mut x, mut y) = (u, v);
    match style {
        "arc" | "arcupper" | "arclower" | "arch" => {
            let k = match style {
                "arcupper" => ((1.0 - v) / 2.0).clamp(0.0, 1.0),
                "arclower" => ((1.0 + v) / 2.0).clamp(0.0, 1.0),
                _ => 1.0,
            };
            if style == "arch" {
                y = v + bend * (1.0 - u * u);
            } else {
                y = v + bend * k * (1.0 - u * u) * 0.8;
            }
        }
        "bulge" | "inflate" | "fisheye" => {
            let r2 = u * u + v * v;
            let k = if style == "fisheye" { 1.0 - bend * 0.6 * (1.0 - r2.min(1.0)) } else { 1.0 - bend * 0.5 * (1.0 - r2.min(1.0)).max(0.0) };
            if style == "bulge" {
                y = v * (1.0 - bend * 0.5 * (1.0 - u * u).max(0.0));
                x = u;
            } else {
                x = u * k;
                y = v * k;
            }
        }
        "shellupper" => y = v + bend * (1.0 - u * u) * ((1.0 - v) / 2.0) * 0.8,
        "shelllower" => y = v - bend * (1.0 - u * u) * ((1.0 + v) / 2.0) * 0.8,
        "flag" => y = v + bend * 0.25 * (u * PI * 2.0).sin(),
        "wave" => {
            y = v + bend * 0.2 * (u * PI * 2.0).sin();
            x = u + bend * 0.1 * (v * PI * 2.0).sin();
        }
        "fish" => y = v * (1.0 + bend * 0.5 * (u * PI).cos()),
        "rise" => y = v + bend * 0.5 * u,
        "squeeze" => x = u * (1.0 + bend * 0.5 * (1.0 - v * v)),
        "twist" => {
            let r = (u * u + v * v).sqrt();
            let a = bend * PI * (1.0 - r).max(0.0);
            let (s, c) = a.sin_cos();
            x = u * c - v * s;
            y = u * s + v * c;
        }
        _ => {}
    }
    // horizontal / vertical distortion: a perspective-like squeeze
    x *= 1.0 + hd * 0.5 * y;
    y *= 1.0 + vd * 0.5 * x;
    (x, y)
}

/// Rigid / similarity moving least squares: maps `v` by the pins (from `p` to `q`).
fn mls(v: (f32, f32), p: &[(f32, f32)], q: &[(f32, f32)], rigid: bool) -> (f32, f32) {
    let mut ws = 0.0;
    let (mut psx, mut psy, mut qsx, mut qsy) = (0.0, 0.0, 0.0, 0.0);
    let w: Vec<f32> = p
        .iter()
        .map(|pi| {
            let d2 = (pi.0 - v.0).powi(2) + (pi.1 - v.1).powi(2);
            1.0 / (d2 + 1e-3)
        })
        .collect();
    for i in 0..p.len() {
        ws += w[i];
        psx += w[i] * p[i].0;
        psy += w[i] * p[i].1;
        qsx += w[i] * q[i].0;
        qsy += w[i] * q[i].1;
    }
    let (psx, psy, qsx, qsy) = (psx / ws, psy / ws, qsx / ws, qsy / ws);
    let (dx, dy) = (v.0 - psx, v.1 - psy);
    let (mut fx, mut fy, mut mu) = (0.0f32, 0.0f32, 0.0f32);
    for i in 0..p.len() {
        let (ax, ay) = (p[i].0 - psx, p[i].1 - psy);
        let (bx, by) = (q[i].0 - qsx, q[i].1 - qsy);
        let c = ax * dx + ay * dy;
        let s = ax * dy - ay * dx;
        fx += w[i] * (bx * c - by * s);
        fy += w[i] * (bx * s + by * c);
        mu += w[i] * (ax * ax + ay * ay);
    }
    if rigid {
        let l = (fx * fx + fy * fy).sqrt();
        let d = (dx * dx + dy * dy).sqrt();
        if l < 1e-9 {
            return (qsx, qsy);
        }
        (qsx + fx / l * d, qsy + fy / l * d)
    } else {
        let mu = mu.max(1e-9);
        (qsx + fx / mu, qsy + fy / mu)
    }
}

/// Bump-mapped lighting from the layer's own luma (Glass and Plastic).
pub(crate) fn bump_light(lb: &mut LayerBuf, ev: &Ev, p: &Props, s: f32, refract: bool) {
    let pm = lb.pm.make_mut();
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut lum: Vec<u8> = pm.data().chunks_exact(4).map(|px| luma(px[0] as f32, px[1] as f32, px[2] as f32) as u8).collect();
    blur_mask(&mut lum, w, h, (ev.f(p, "soft") * s / 2.0).max(0.3));
    let height = ev.f(p, "height");
    let disp = if refract { ev.f(p, "displace") * s } else { 0.0 };
    let ang = ev.f(p, "angle").to_radians();
    let (lx, ly) = (ang.cos(), ang.sin());
    let (light, spec) = (ev.f(p, "light"), ev.f(p, "specular"));
    let src = pm.data().to_vec();
    let at = |x: i32, y: i32| lum[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize] as f32 / 255.0;
    pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let y = y as i32;
        for x in 0..w as i32 {
            let o = &mut row[x as usize * 4..x as usize * 4 + 4];
            if o[3] == 0 {
                continue;
            }
            let gx = (at(x + 1, y) - at(x - 1, y)) * height * 4.0;
            let gy = (at(x, y + 1) - at(x, y - 1)) * height * 4.0;
            let c = if disp > 0.0 {
                let sp = sample(&src, w as i32, h as i32, x as f32 + 0.5 + gx * disp, y as f32 + 0.5 + gy * disp);
                let a = sp[3] / 255.0;
                if a > 0.0 {
                    [sp[0] / 255.0 / a, sp[1] / 255.0 / a, sp[2] / 255.0 / a, o[3] as f32 / 255.0]
                } else {
                    straight(o)
                }
            } else {
                straight(o)
            };
            // normal from the gradient, lit from the light direction (and the viewer for the highlight)
            let (nx, ny, nz) = (-gx, -gy, 1.0f32);
            let l = (nx * nx + ny * ny + nz * nz).sqrt();
            let (nx, ny, nz) = (nx / l, ny / l, nz / l);
            let (ldx, ldy, ldz) = (lx * 0.7, ly * 0.7, 0.714);
            let diff = (nx * ldx + ny * ldy + nz * ldz).max(0.0);
            let hz = ((ldz + 1.0) / 2.0).max(1e-3);
            let hl = (nx * ldx * 0.5 + ny * ldy * 0.5 + nz * hz).max(0.0).powf(24.0);
            let k = 1.0 + (diff - 0.714) * light;
            let sp = hl * spec;
            put(o, c[0] * k + sp, c[1] * k + sp, c[2] * k + sp, c[3]);
        }
    });
}

/// Applies one of this module's effects. Returns false when `name` isn't one of them.
pub fn apply(name: &str, ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) -> bool {
    let s = cx.scale;
    let (ox, oy) = (lb.x, lb.y);
    match name {
        // ------------------------------------------------------------ color
        "blackandwhite" => {
            let wts = ["reds", "yellows", "greens", "cyans", "blues", "magentas"].map(|k| ev.f(p, k) / 100.0);
            let tint = ev.color(p, "tint");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let g = bw_gray(c, wts).clamp(0.0, 1.0);
                if tint.a > 0.0 {
                    let (h, sat, _) = rgb_to_hsl(tint.r, tint.g, tint.b);
                    let (r, gg, b) = hsl_to_rgb(h, sat * tint.a, g);
                    [r, gg, b, c[3]]
                } else {
                    [g, g, g, c[3]]
                }
            });
        }
        "colorbalance" => {
            let v = ["shadowR", "shadowG", "shadowB", "midR", "midG", "midB", "hiR", "hiG", "hiB"].map(|k| ev.f(p, k) / 100.0);
            let keep = ev.bool(p, "preserve");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let l = luma(c[0], c[1], c[2]);
                let ws = 1.0 - smoothstep(0.0, 0.5, l);
                let wh = smoothstep(0.5, 1.0, l);
                let wm = (1.0 - ws - wh).max(0.0);
                let mut o = [0.0f32; 3];
                for k in 0..3 {
                    o[k] = c[k] + 0.35 * (v[k] * ws + v[3 + k] * wm + v[6 + k] * wh);
                }
                if keep {
                    let l2 = luma(o[0], o[1], o[2]).max(1e-4);
                    let f = l / l2;
                    for x in o.iter_mut() {
                        *x *= f;
                    }
                }
                [o[0], o[1], o[2], c[3]]
            });
        }
        "colorama" => {
            let input = ev.str(p, "input");
            let phase = ev.f(p, "phase") / 360.0;
            let cycles = ev.f(p, "cycles");
            let pal = palette(&ev.str(p, "palette"), ev.color(p, "c1"), ev.color(p, "c2"), ev.color(p, "c3"));
            let amt = ev.f(p, "amount");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let t = (channel_of(&input, c) * cycles + phase).rem_euclid(1.0);
                let o = pal_at(&pal, t);
                [c[0] + (o[0] - c[0]) * amt, c[1] + (o[1] - c[1]) * amt, c[2] + (o[2] - c[2]) * amt, c[3]]
            });
        }
        "equalize" => {
            let pm = lb.pm.make_mut();
            let per = ev.str(p, "mode") == "rgb";
            let amt = ev.f(p, "amount");
            let mut hist = [[0u32; 256]; 4];
            for px in pm.data().chunks_exact(4) {
                if px[3] == 0 {
                    continue;
                }
                let c = straight(px);
                for k in 0..3 {
                    hist[k][(c[k] * 255.0).clamp(0.0, 255.0) as usize] += 1;
                }
                hist[3][(luma(c[0], c[1], c[2]) * 255.0).clamp(0.0, 255.0) as usize] += 1;
            }
            let cdf = |h: &[u32; 256]| -> [f32; 256] {
                let total: u32 = h.iter().sum();
                let mut out = [0f32; 256];
                let mut acc = 0u32;
                for (i, v) in h.iter().enumerate() {
                    acc += v;
                    out[i] = acc as f32 / total.max(1) as f32;
                }
                out
            };
            let maps = [cdf(&hist[0]), cdf(&hist[1]), cdf(&hist[2]), cdf(&hist[3])];
            map_px(pm, ox, oy, |_, _, c| {
                let mut o = [c[0], c[1], c[2]];
                if per {
                    for k in 0..3 {
                        o[k] = maps[k][(c[k] * 255.0).clamp(0.0, 255.0) as usize];
                    }
                } else {
                    let l = luma(c[0], c[1], c[2]);
                    let nl = maps[3][(l * 255.0).clamp(0.0, 255.0) as usize];
                    let f = if l > 1e-4 { nl / l } else { 1.0 };
                    for x in o.iter_mut() {
                        *x *= f;
                    }
                }
                [c[0] + (o[0] - c[0]) * amt, c[1] + (o[1] - c[1]) * amt, c[2] + (o[2] - c[2]) * amt, c[3]]
            });
        }
        "gammapedestalgain" => {
            let g = ["rGamma", "gGamma", "bGamma"].map(|k| ev.f(p, k).max(0.01));
            let pd = ["rPedestal", "gPedestal", "bPedestal"].map(|k| ev.f(p, k));
            let gn = ["rGain", "gGain", "bGain"].map(|k| ev.f(p, k));
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let mut o = [0.0f32; 3];
                for k in 0..3 {
                    o[k] = pd[k] + gn[k] * c[k].max(0.0).powf(1.0 / g[k]);
                }
                [o[0], o[1], o[2], c[3]]
            });
        }
        "shadowhighlight" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let mut lum: Vec<u8> = pm.data().chunks_exact(4).map(|px| luma(px[0] as f32, px[1] as f32, px[2] as f32) as u8).collect();
            blur_mask(&mut lum, w, h, (ev.f(p, "radius") * s / 2.0).max(0.5));
            let (sh, hi) = (ev.f(p, "shadows") / 100.0, ev.f(p, "highlights") / 100.0);
            let tw = (ev.f(p, "tonal") / 100.0).clamp(0.01, 1.0);
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let c = straight(o);
                    let l = lum[y * w + x] as f32 / 255.0;
                    let ms = 1.0 - smoothstep(0.0, tw, l);
                    let mh = smoothstep(1.0 - tw, 1.0, l);
                    let k = (1.0 + sh * ms * 1.6) * (1.0 - hi * mh * 0.6);
                    put(o, c[0] * k, c[1] * k, c[2] * k, c[3]);
                }
            });
        }
        "cineon" => {
            let to_lin = ev.str(p, "mode") != "lintolog";
            let (bp, wp, g) = (ev.f(p, "black"), ev.f(p, "white"), ev.f(p, "gamma").max(0.1));
            let off = 10f32.powf((bp - wp) * 0.002 / 0.6 * g / 1.7);
            let lin = move |x: f32| -> f32 { ((10f32.powf((x * 1023.0 - wp) * 0.002 / 0.6 * g / 1.7) - off) / (1.0 - off)).clamp(0.0, 1.0) };
            let log = move |y: f32| -> f32 { ((wp + (y * (1.0 - off) + off).max(1e-6).log10() * 0.6 / 0.002 * 1.7 / g) / 1023.0).clamp(0.0, 1.0) };
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let f = |v: f32| if to_lin { lin(v) } else { log(v) };
                [f(c[0]), f(c[1]), f(c[2]), c[3]]
            });
        }
        // ------------------------------------------------------------ channel
        "setchannels" => {
            let src = ["red", "green", "blue", "alpha"].map(|k| ev.str(p, k));
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| [channel_of(&src[0], c), channel_of(&src[1], c), channel_of(&src[2], c), channel_of(&src[3], c)]);
        }
        "minimax" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let r = (ev.f(p, "radius") * s).round().max(0.0) as usize;
            let op = ev.str(p, "op");
            let chans: Vec<usize> = match ev.str(p, "channel").as_str() {
                "rgb" => vec![0, 1, 2],
                "alpha" => vec![3],
                "red" => vec![0],
                "green" => vec![1],
                "blue" => vec![2],
                _ => vec![0, 1, 2, 3],
            };
            let mut pl = planes(pm);
            for c in chans {
                pl[c] = match op.as_str() {
                    "min" => minmax_plane(&pl[c], w, h, r, false),
                    "maxmin" => minmax_plane(&minmax_plane(&pl[c], w, h, r, true), w, h, r, false),
                    "minmax" => minmax_plane(&minmax_plane(&pl[c], w, h, r, false), w, h, r, true),
                    _ => minmax_plane(&pl[c], w, h, r, true),
                };
            }
            set_planes(pm, &pl);
        }
        "arithmetic" => {
            let op = ev.str(p, "op");
            let k = ["r", "g", "b"].map(|n| ev.f(p, n).clamp(0.0, 255.0) as u32);
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let mut o = [0.0f32; 3];
                for i in 0..3 {
                    let v = (c[i] * 255.0).round().clamp(0.0, 255.0) as u32;
                    let r = match op.as_str() {
                        "and" => v & k[i],
                        "or" => v | k[i],
                        "xor" => v ^ k[i],
                        "subtract" => v.saturating_sub(k[i]),
                        "difference" => v.abs_diff(k[i]),
                        "min" => v.min(k[i]),
                        "max" => v.max(k[i]),
                        "multiply" => v * k[i] / 255,
                        "screen" => 255 - (255 - v) * (255 - k[i]) / 255,
                        _ => (v + k[i]).min(255),
                    };
                    o[i] = r as f32 / 255.0;
                }
                [o[0], o[1], o[2], c[3]]
            });
        }
        "unmult" => {
            let amt = ev.f(p, "amount").clamp(0.0, 1.0);
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(4).for_each(|px| {
                let m = px[0].max(px[1]).max(px[2]) as f32;
                let a = px[3] as f32;
                let na = a + (m - a) * amt;
                px[3] = na.round().clamp(0.0, 255.0) as u8;
                for c in 0..3 {
                    px[c] = px[c].min(px[3]);
                }
            });
        }
        "removecolormatting" => {
            let m = ev.color(p, "color");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let a = c[3].max(1e-3);
                [(c[0] - m.r * (1.0 - a)) / a, (c[1] - m.g * (1.0 - a)) / a, (c[2] - m.b * (1.0 - a)) / a, c[3]]
            });
        }
        "solidcomposite" => {
            let col = ev.color(p, "color");
            let (so, lo) = (ev.f(p, "opacity").clamp(0.0, 1.0) * col.a, ev.f(p, "source").clamp(0.0, 1.0));
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(4).for_each(|px| {
                let la = px[3] as f32 / 255.0 * lo;
                let out_a = la + so * (1.0 - la);
                let mix = |c: u8, k: f32| c as f32 / 255.0 * lo + k * so * (1.0 - la);
                let (r, g, b) = (mix(px[0], col.r), mix(px[1], col.g), mix(px[2], col.b));
                px[0] = (r * 255.0 + 0.5).min(255.0) as u8;
                px[1] = (g * 255.0 + 0.5).min(255.0) as u8;
                px[2] = (b * 255.0 + 0.5).min(255.0) as u8;
                px[3] = (out_a * 255.0 + 0.5).min(255.0) as u8;
            });
        }
        // ------------------------------------------------------------ keying
        "colorrange" => {
            let key = ev.color(p, "color");
            let space = ev.str(p, "space");
            let (range, soft) = (ev.f(p, "range"), ev.f(p, "soft").max(1e-4));
            let conv = |r: f32, g: f32, b: f32| -> [f32; 3] {
                match space.as_str() {
                    "rgb" => [r, g, b],
                    "yuv" => [luma(r, g, b), (b - luma(r, g, b)) * 0.56, (r - luma(r, g, b)) * 0.71],
                    _ => {
                        // a cheap perceptual space: lightness plus opponent channels
                        let l = luma(r, g, b).powf(1.0 / 2.2);
                        [l, (r - g) * 0.6, (r + g - 2.0 * b) * 0.3]
                    }
                }
            };
            let k = conv(key.r, key.g, key.b);
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let v = conv(c[0], c[1], c[2]);
                let d = ((v[0] - k[0]).powi(2) + (v[1] - k[1]).powi(2) + (v[2] - k[2]).powi(2)).sqrt();
                [c[0], c[1], c[2], c[3] * smoothstep(range, range + soft, d)]
            });
        }
        "extract" => {
            let ch = ev.str(p, "channel");
            let (bk, wt, sb, sw) = (ev.f(p, "black"), ev.f(p, "white"), ev.f(p, "softBlack"), ev.f(p, "softWhite"));
            let inv = ev.bool(p, "invert");
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let v = channel_of(&ch, c);
                let lo = if sb > 0.0 { smoothstep(bk - sb, bk, v) } else if v >= bk { 1.0 } else { 0.0 };
                let hi = if sw > 0.0 { 1.0 - smoothstep(wt, wt + sw, v) } else if v <= wt { 1.0 } else { 0.0 };
                let k = lo * hi;
                [c[0], c[1], c[2], c[3] * if inv { 1.0 - k } else { k }]
            });
        }
        "linearkey" => {
            let key = ev.color(p, "color");
            let by = ev.str(p, "match");
            let (tol, soft) = (ev.f(p, "tolerance"), ev.f(p, "soft").max(1e-4));
            let keep = ev.str(p, "mode") == "keep";
            let (kh, ks, _) = rgb_to_hsl(key.r, key.g, key.b);
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| {
                let d = match by.as_str() {
                    "hue" => {
                        let (h, _, _) = rgb_to_hsl(c[0], c[1], c[2]);
                        let dh = (h - kh).abs();
                        dh.min(1.0 - dh) * 2.0
                    }
                    "chroma" => {
                        let (h, sat, _) = rgb_to_hsl(c[0], c[1], c[2]);
                        let dh = (h - kh).abs();
                        (dh.min(1.0 - dh) * 2.0 + (sat - ks).abs()) / 2.0
                    }
                    _ => ((c[0] - key.r).powi(2) + (c[1] - key.g).powi(2) + (c[2] - key.b).powi(2)).sqrt() / 3f32.sqrt(),
                };
                let k = smoothstep(tol, tol + soft, d);
                [c[0], c[1], c[2], c[3] * if keep { 1.0 - k } else { k }]
            });
        }
        // ------------------------------------------------------------ noise
        "median" | "dust" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let r = (ev.f(p, "radius") * s).round().clamp(0.0, 12.0) as usize;
            let pl = planes(pm);
            let med = [median_plane(&pl[0], w, h, r), median_plane(&pl[1], w, h, r), median_plane(&pl[2], w, h, r), median_plane(&pl[3], w, h, r)];
            if name == "median" {
                set_planes(pm, &med);
            } else {
                let thr = (ev.f(p, "threshold") * 255.0).max(0.0);
                let mut out = pl.clone();
                for i in 0..w * h {
                    let d = (0..3).map(|c| (pl[c][i] as f32 - med[c][i] as f32).abs()).fold(0.0, f32::max);
                    if d > thr {
                        for c in 0..4 {
                            out[c][i] = med[c][i];
                        }
                    }
                }
                set_planes(pm, &out);
            }
        }
        "noisealpha" => {
            let amt = ev.f(p, "amount");
            let size = (ev.f(p, "size") * s).max(1.0);
            let seed = cx.seed ^ if ev.bool(p, "animated") { cx.frame as u64 * 0x9E37 } else { 0 };
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let n = rnd(((x as i32 + ox) as f32 / size) as u32, ((y as i32 + oy) as f32 / size) as u32, seed);
                    let k = 1.0 - amt * n;
                    for c in o.iter_mut() {
                        *c = (*c as f32 * k + 0.5) as u8;
                    }
                }
            });
        }
        "noisehls" => {
            let (hn, ln, sn) = (ev.f(p, "hue") / 100.0, ev.f(p, "lightness") / 100.0, ev.f(p, "saturation") / 100.0);
            let size = (ev.f(p, "size") * s).max(1.0);
            let seed = cx.seed ^ if ev.bool(p, "animated") { cx.frame as u64 * 0x9E37 } else { 0 };
            map_px(lb.pm.make_mut(), ox, oy, |gx, gy, c| {
                let (ix, iy) = ((gx / size) as u32, (gy / size) as u32);
                let (h, sat, l) = rgb_to_hsl(c[0], c[1], c[2]);
                let r = |k: u64| rnd(ix, iy, seed.wrapping_add(k)) - 0.5;
                let (r2, g2, b2) = hsl_to_rgb((h + r(1) * hn).rem_euclid(1.0), (sat + r(2) * sn * 2.0).clamp(0.0, 1.0), (l + r(3) * ln * 2.0).clamp(0.0, 1.0));
                [r2, g2, b2, c[3]]
            });
        }
        "removegrain" => {
            let pm = lb.pm.make_mut();
            let mut bl = pm.clone();
            blur_pixmap(&mut bl, (ev.f(p, "radius") * s).max(0.5), 0);
            let k = ev.f(p, "strength").clamp(0.0, 1.0);
            let thr = 0.02 + 0.15 * k;
            let src = pm.data().to_vec();
            let w = pm.width() as usize;
            pixel::lerp_into(pm, &bl, |x, y, bp| {
                let i = (y as usize * w + x as usize) * 4;
                let d = (luma(src[i] as f32, src[i + 1] as f32, src[i + 2] as f32) - luma(bp[0] as f32, bp[1] as f32, bp[2] as f32)) / 255.0;
                k * (-(d * d) / (2.0 * thr * thr)).exp()
            });
        }
        // ------------------------------------------------------------ blur
        "channelblur" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let rad = ["red", "green", "blue", "alpha"].map(|k| ev.f(p, k) * s / 2.0);
            if rad.iter().all(|r| *r < 0.3) {
                return true;
            }
            let mut pl = planes(pm);
            for c in 0..4 {
                if rad[c] >= 0.3 {
                    blur_mask(&mut pl[c], w, h, rad[c]);
                }
            }
            set_planes(pm, &pl);
        }
        "compoundblur" => {
            let pm = lb.pm.make_mut();
            let mx = ev.f(p, "max") * s / 2.0;
            if mx < 0.3 {
                return true;
            }
            let inv = ev.bool(p, "invert");
            let lv: Vec<Pixmap> = (0..4)
                .map(|i| {
                    let mut b = pm.clone();
                    let sg = mx * i as f32 / 3.0;
                    if sg > 0.3 {
                        blur_pixmap(&mut b, sg, 0);
                    }
                    b
                })
                .collect();
            let src = pm.data().to_vec();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    let a = src[i + 3] as f32;
                    let l = if a > 0.0 { luma(src[i] as f32, src[i + 1] as f32, src[i + 2] as f32) / a } else { 0.0 };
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
        "vectorblur" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let amt = ev.f(p, "amount") * s;
            if amt < 0.5 {
                return true;
            }
            let off = ev.f(p, "angle").to_radians();
            let src = pm.data().to_vec();
            let mut lum: Vec<u8> = src.chunks_exact(4).map(|px| luma(px[0] as f32, px[1] as f32, px[2] as f32) as u8).collect();
            blur_mask(&mut lum, w as usize, h as usize, 2.0);
            let at = |x: i32, y: i32| lum[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize] as f32;
            let n = 9;
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w {
                    let (gx, gy) = (at(x + 1, y) - at(x - 1, y), at(x, y + 1) - at(x, y - 1));
                    // along the contour: perpendicular to the gradient
                    let a = gy.atan2(-gx) + off;
                    let (dx, dy) = (a.cos() * amt / n as f32, a.sin() * amt / n as f32);
                    let mut acc = [0f32; 4];
                    for k in -(n / 2)..=(n / 2) {
                        let sp = sample(&src, w, h, x as f32 + 0.5 + dx * k as f32, y as f32 + 0.5 + dy * k as f32);
                        for c in 0..4 {
                            acc[c] += sp[c];
                        }
                    }
                    let cnt = (n / 2 * 2 + 1) as f32;
                    for c in 0..4 {
                        row[x as usize * 4 + c] = (acc[c] / cnt + 0.5).min(255.0) as u8;
                    }
                }
            });
            pixel::fix_premul(pm.data_mut());
        }
        "crossblur" => {
            let pm = lb.pm.make_mut();
            let (rx, ry) = (ev.f(p, "radiusX") * s / 2.0, ev.f(p, "radiusY") * s / 2.0);
            if rx > 0.3 {
                blur_pixmap(pm, rx, 1);
            }
            if ry > 0.3 {
                blur_pixmap(pm, ry, 2);
            }
        }
        // ------------------------------------------------------------ distort
        "spherize" => {
            let c = ev.vec(p, "center");
            let (cxp, cyp) = (c.0 as f32 * s, c.1 as f32 * s);
            let r = (ev.f(p, "radius") * s).max(1.0);
            let amt = ev.f(p, "amount").clamp(-1.0, 1.0);
            remap_out(lb, |x, y| {
                let (dx, dy) = ((x - cxp) / r, (y - cyp) / r);
                let d = (dx * dx + dy * dy).sqrt();
                if d >= 1.0 || d < 1e-6 {
                    return Some((x, y));
                }
                // spherical: a point at d on the sphere reads from asin-mapped radius
                let sph = (d.asin() / (PI / 2.0)).clamp(0.0, 1.0);
                let nd = if amt >= 0.0 { d + (sph - d) * amt } else { d + (d * d - d) * (-amt) };
                let k = nd / d;
                Some((cxp + dx * k * r, cyp + dy * k * r))
            });
        }
        "magnify" => {
            let c = ev.vec(p, "center");
            let (cxp, cyp) = (c.0 as f32 * s, c.1 as f32 * s);
            let r = (ev.f(p, "size") * s).max(1.0);
            let mag = (ev.f(p, "mag") / 100.0).max(0.01);
            let feather = ev.f(p, "feather") * s;
            let square = ev.str(p, "shape") == "square";
            let border = ev.f(p, "border") * s;
            let bc = ev.color(p, "borderColor");
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w as usize {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let (dx, dy) = (gx - cxp, gy - cyp);
                    let d = if square { dx.abs().max(dy.abs()) } else { (dx * dx + dy * dy).sqrt() };
                    if d > r + border {
                        continue;
                    }
                    let o = &mut row[x * 4..x * 4 + 4];
                    if d > r {
                        put(o, bc.r, bc.g, bc.b, bc.a);
                        continue;
                    }
                    let sp = sample(sd, w, h, cxp + dx / mag - ox as f32, cyp + dy / mag - oy as f32);
                    let k = if feather > 0.0 { 1.0 - smoothstep(r - feather, r, d) } else { 1.0 };
                    for c in 0..4 {
                        o[c] = (o[c] as f32 * (1.0 - k) + sp[c] * k + 0.5).min(255.0) as u8;
                    }
                }
            });
            pixel::fix_premul(pm.data_mut());
        }
        "warp" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let style = ev.str(p, "style");
            let (bend, hd, vd) = (ev.f(p, "bend") / 100.0, ev.f(p, "hdist") / 100.0, ev.f(p, "vdist") / 100.0);
            let vertical = ev.str(p, "axis") == "v";
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            remap_out(lb, |x, y| {
                let (mut u, mut v) = ((x - ccx) / (bw / 2.0), (y - ccy) / (bh / 2.0));
                if vertical {
                    std::mem::swap(&mut u, &mut v);
                }
                let (mut a, mut b) = warp_style(&style, u, v, -bend, -hd, -vd);
                if vertical {
                    std::mem::swap(&mut a, &mut b);
                }
                Some((ccx + a * bw / 2.0, ccy + b * bh / 2.0))
            });
        }
        "split" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (p1, p2) = (ev.vec(p, "p1"), ev.vec(p, "p2"));
            let (ax, ay) = (bx + p1.0 as f32 * bw, by + p1.1 as f32 * bh);
            let (bx2, by2) = (bx + p2.0 as f32 * bw, by + p2.1 as f32 * bh);
            let open = ev.f(p, "split") * s;
            let (lx, ly) = (bx2 - ax, by2 - ay);
            let len = (lx * lx + ly * ly).sqrt().max(1e-3);
            let (tx, ty) = (lx / len, ly / len);
            let (nx, ny) = (-ty, tx);
            remap_out(lb, |x, y| {
                let (dx, dy) = (x - ax, y - ay);
                let t = (dx * tx + dy * ty) / len;
                let d = dx * nx + dy * ny;
                let wdt = if (0.0..=1.0).contains(&t) { open * (t * PI).sin() } else { 0.0 };
                if d.abs() < wdt / 2.0 {
                    return None;
                }
                let sd = d - d.signum() * wdt / 2.0;
                Some((ax + tx * t * len + nx * sd, ay + ty * t * len + ny * sd))
            });
        }
        "pageturn" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let f = ev.vec(p, "fold");
            let (fx, fy) = (bx + f.0 as f32 * bw, by + f.1 as f32 * bh);
            let ang = ev.f(p, "direction").to_radians();
            let (dx, dy) = (ang.cos(), ang.sin());
            let r = (ev.f(p, "radius") * s).max(1.0);
            let back = ev.color(p, "backColor");
            let bop = ev.f(p, "backOpacity").clamp(0.0, 1.0);
            let shade = ev.bool(p, "light");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x, lb.y);
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let inside = |x: f32, y: f32| x >= bx && y >= by && x < bx + bw && y < by + bh;
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w as usize {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let d = (gx - fx) * dx + (gy - fy) * dy;
                    // candidates, top first: the flat back of the turned part, the back
                    // half of the curl, its front half, the page itself
                    let mut cands: Vec<(f32, bool, f32)> = vec![];
                    if d < 0.0 {
                        cands.push((PI * r - d, true, 0.75));
                    } else if d <= r {
                        let a = (d / r).asin();
                        cands.push((r * (PI - a), true, 0.6 + 0.4 * a.cos()));
                        cands.push((r * a, false, 0.55 + 0.45 * a.cos()));
                    }
                    if d < 0.0 {
                        cands.push((d, false, 1.0));
                    }
                    let o = &mut row[x * 4..x * 4 + 4];
                    o.copy_from_slice(&[0, 0, 0, 0]);
                    for (sdist, is_back, lightk) in cands {
                        let (sx, sy) = (gx + (sdist - d) * dx, gy + (sdist - d) * dy);
                        if !inside(sx, sy) {
                            continue;
                        }
                        let sp = sample(sd, w, h, sx - ox as f32, sy - oy as f32);
                        if sp[3] < 1.0 {
                            continue;
                        }
                        let k = if shade { lightk } else { 1.0 };
                        if is_back {
                            let a = sp[3] / 255.0;
                            let (r0, g0, b0) = if a > 0.0 { (sp[0] / 255.0 / a, sp[1] / 255.0 / a, sp[2] / 255.0 / a) } else { (0.0, 0.0, 0.0) };
                            let mixc = |c: f32, b: f32| (c * (1.0 - bop) + b * bop) * k;
                            put(o, mixc(r0, back.r), mixc(g0, back.g), mixc(b0, back.b), a);
                        } else {
                            for c in 0..3 {
                                o[c] = (sp[c] * k + 0.5).min(255.0) as u8;
                            }
                            o[3] = (sp[3] + 0.5).min(255.0) as u8;
                        }
                        break;
                    }
                }
            });
        }
        "cylinder" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let rot = ev.f(p, "rotation").to_radians();
            let rf = ev.f(p, "radius").max(0.05);
            let r = bw * rf;
            let light = ev.bool(p, "light");
            let la = ev.f(p, "lightAngle").to_radians();
            let ccx = bx + bw / 2.0;
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let circ = 2.0 * PI * r;
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w as usize {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let o = &mut row[x * 4..x * 4 + 4];
                    let dx = (gx - ccx) / r;
                    if dx.abs() >= 1.0 {
                        o.copy_from_slice(&[0, 0, 0, 0]);
                        continue;
                    }
                    let a = dx.asin() + rot;
                    // texture coordinate around the cylinder, wrapped
                    let u = (a * r).rem_euclid(circ) / circ.max(1.0);
                    let sx = bx + (u * circ).rem_euclid(bw.max(1.0));
                    let sp = sample(sd, w, h, sx - ox as f32, gy - oy as f32);
                    let k = if light { (0.35 + 0.65 * (dx.asin() - la * 0.5).cos().max(0.0)).min(1.2) } else { 1.0 };
                    for c in 0..3 {
                        o[c] = (sp[c] * k + 0.5).clamp(0.0, sp[3]) as u8;
                    }
                    o[3] = (sp[3] + 0.5).min(255.0) as u8;
                }
            });
            let _ = by;
            let _ = bh;
        }
        "sphere" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let r = (ev.f(p, "radius") * s).max(1.0);
            let (rx, ry, rz) = (ev.f(p, "rotX").to_radians(), ev.f(p, "rotY").to_radians(), ev.f(p, "rotZ").to_radians());
            let light = ev.bool(p, "light");
            let (la, lh) = (ev.f(p, "lightAngle").to_radians(), ev.f(p, "lightHeight").to_radians());
            let ldir = (la.cos() * lh.cos(), la.sin() * lh.cos(), lh.sin());
            let (amb, spec) = (ev.f(p, "ambient"), ev.f(p, "specular"));
            let src = lb.pm.get().clone();
            let (sw, sh) = (src.width() as i32, src.height() as i32);
            let (sox, soy) = (ox, oy);
            // the sphere's own buffer
            let r_i = r.ceil().min(1e5) as i32 + 1;
            let full = IRect { x: (ccx - r_i as f32) as i32, y: (ccy - r_i as f32) as i32, w: 2 * r_i + 1, h: 2 * r_i + 1 };
            // only the part of the sphere inside the frame
            let rect = full.intersect(&IRect { x: 0, y: 0, w: cx.out_w, h: cx.out_h });
            if rect.is_empty() {
                *lb = LayerBuf { pm: pixel::Pm::Owned(new_pixmap(1, 1)), x: 0, y: 0 };
                return true;
            }
            let Some(mut out) = LayerBuf::new(rect.x, rect.y, rect.w as u32, rect.h as u32) else { return true };
            let sd = src.data();
            let (cs_x, sn_x, cs_y, sn_y, cs_z, sn_z) = (rx.cos(), rx.sin(), ry.cos(), ry.sin(), rz.cos(), rz.sin());
            let opm = out.pm.make_mut();
            let ow = opm.width() as usize;
            opm.data_mut().par_chunks_mut(ow * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + rect.y) as f32 + 0.5;
                for x in 0..ow {
                    let gx = (x as i32 + rect.x) as f32 + 0.5;
                    let (nx, ny) = ((gx - ccx) / r, (gy - ccy) / r);
                    let d2 = nx * nx + ny * ny;
                    if d2 >= 1.0 {
                        continue;
                    }
                    let nz = (1.0 - d2).sqrt();
                    // undo the sphere's rotation to find the texture point (Z, then Y, then X)
                    let (mut px, mut py, mut pz) = (nx, ny, nz);
                    (px, py) = (px * cs_z + py * sn_z, -px * sn_z + py * cs_z);
                    (px, pz) = (px * cs_y - pz * sn_y, px * sn_y + pz * cs_y);
                    (py, pz) = (py * cs_x + pz * sn_x, -py * sn_x + pz * cs_x);
                    let lon = px.atan2(pz);
                    let lat = py.clamp(-1.0, 1.0).asin();
                    let u = 0.5 + lon / (2.0 * PI);
                    let v = 0.5 + lat / PI;
                    let sp = sample(sd, sw, sh, bx + u * bw - sox as f32, by + v * bh - soy as f32);
                    let o = &mut row[x * 4..x * 4 + 4];
                    if light {
                        let diff = (nx * ldir.0 + ny * ldir.1 + nz * ldir.2).max(0.0);
                        let k = amb + (1.0 - amb) * diff;
                        let hz = (ldir.2 + 1.0).max(1e-3);
                        let hl = ((nx * ldir.0 + ny * ldir.1 + nz * hz) / (ldir.0 * ldir.0 + ldir.1 * ldir.1 + hz * hz).sqrt()).max(0.0).powf(30.0) * spec;
                        let a = sp[3];
                        for c in 0..3 {
                            o[c] = (sp[c] * k + hl * a).clamp(0.0, a) as u8;
                        }
                        o[3] = a.round().min(255.0) as u8;
                    } else {
                        for c in 0..4 {
                            o[c] = (sp[c] + 0.5).min(255.0) as u8;
                        }
                    }
                }
            });
            *lb = out;
        }
        "tiler" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let sc = (ev.f(p, "scale") / 100.0).clamp(0.01, 1.0);
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (bx + c.0 as f32 * bw, by + c.1 as f32 * bh);
            remap_out(lb, |x, y| {
                let (u, v) = ((x - ccx) / sc + ccx - bx, (y - ccy) / sc + ccy - by);
                Some((bx + u.rem_euclid(bw), by + v.rem_euclid(bh)))
            });
        }
        "flomotion" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let k1 = ev.vec(p, "knot1");
            let k2 = ev.vec(p, "knot2");
            let (a1, a2) = (ev.f(p, "amount1"), ev.f(p, "amount2"));
            let size = ev.f(p, "size").max(0.01) * bw.max(bh);
            let knots = [(bx + k1.0 as f32 * bw, by + k1.1 as f32 * bh, a1), (bx + k2.0 as f32 * bw, by + k2.1 as f32 * bh, a2)];
            remap_out(lb, |x, y| {
                let (mut sx, mut sy) = (x, y);
                for (kx, ky, a) in knots {
                    let (dx, dy) = (x - kx, y - ky);
                    let f = (-(dx * dx + dy * dy) / (size * size)).exp() * a;
                    sx += dx * f;
                    sy += dy * f;
                }
                Some((sx, sy))
            });
        }
        "puppet" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let rest: Vec<(f32, f32)> = ev
                .str(p, "pins")
                .split_whitespace()
                .filter_map(|q| q.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?))))
                .take(8)
                .map(|(u, v)| (bx + u * bw, by + v * bh))
                .collect();
            if rest.len() < 2 {
                return true;
            }
            let moved: Vec<(f32, f32)> = rest
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let d = ev.vec(p, &format!("d{}", i + 1));
                    (r.0 + d.0 as f32 * s, r.1 + d.1 as f32 * s)
                })
                .collect();
            if rest.iter().zip(&moved).all(|(a, b)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01) {
                return true;
            }
            let rigid = ev.str(p, "mode") != "similar";
            to_frame(lb, cx);
            // inverse: from where the pins are now back to where they rest
            remap_out(lb, |x, y| Some(mls((x, y), &moved, &rest, rigid)));
        }
        "displacemap" => {
            let by_ = ev.str(p, "by");
            let (hx, vy) = (ev.f(p, "h") * s, ev.f(p, "v") * s);
            let scale = (ev.f(p, "scale") * s).max(1.0);
            let z = (ev.t * ev.num(p, "speed")) as f32;
            let seed = cx.seed as u32;
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data().to_vec();
            remap_out(lb, |x, y| {
                let (u, v) = if by_ == "noise" {
                    (fbm(x / scale, y / scale, z, 3.0, Kind::Smooth, seed) - 0.5, fbm(x / scale + 31.7, y / scale - 12.3, z, 3.0, Kind::Smooth, seed) - 0.5)
                } else {
                    let (lx, ly) = ((x - ox as f32) as i32, (y - oy as f32) as i32);
                    if lx < 0 || ly < 0 || lx >= w || ly >= h {
                        return Some((x, y));
                    }
                    let i = ((ly * w + lx) * 4) as usize;
                    let c = straight(&sd[i..i + 4]);
                    let m = channel_of(&by_, c) - 0.5;
                    (m, m)
                };
                Some((x + u * hx * 2.0, y + v * vy * 2.0))
            });
        }
        // ------------------------------------------------------------ perspective
        "anaglyph" => {
            let off = ev.f(p, "offset") * s / 2.0;
            let mode = ev.str(p, "mode");
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let l = sample(sd, w, h, fx + off, fy);
                    let r = sample(sd, w, h, fx - off, fy);
                    let ll = luma(l[0], l[1], l[2]);
                    let rl = luma(r[0], r[1], r[2]);
                    let a = l[3].max(r[3]);
                    let (cr, cg, cb) = match mode.as_str() {
                        "redblue" => (ll, 0.0, rl),
                        "greenmagenta" => (rl, ll, rl),
                        _ => (ll, rl, rl),
                    };
                    let o = &mut row[x * 4..x * 4 + 4];
                    o[0] = cr.clamp(0.0, a) as u8;
                    o[1] = cg.clamp(0.0, a) as u8;
                    o[2] = cb.clamp(0.0, a) as u8;
                    o[3] = a.round().min(255.0) as u8;
                }
            });
        }
        "radialshadow" => {
            let lp = ev.vec(p, "light");
            let (lx, ly) = (lp.0 as f32 * s, lp.1 as f32 * s);
            let k = 1.0 + ev.f(p, "distance").max(0.0) / 100.0;
            let op = ev.f(p, "opacity").clamp(0.0, 1.0);
            let soft = ev.f(p, "soft") * s / 2.0;
            let col = ev.color(p, "color");
            let alone = ev.bool(p, "alone");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x, lb.y);
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let mut sh = new_pixmap(w as u32, h as u32);
            sh.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w as usize {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let (sx, sy) = (lx + (gx - lx) / k, ly + (gy - ly) / k);
                    let a = sample(sd, w, h, sx - ox as f32, sy - oy as f32)[3] / 255.0 * op * col.a;
                    put(&mut row[x * 4..x * 4 + 4], col.r, col.g, col.b, a);
                }
            });
            if soft > 0.3 {
                blur_pixmap(&mut sh, soft, 0);
            }
            if !alone {
                pixel::src_over(&mut sh, &src, 0, 0, 1.0);
            }
            *lb.pm.make_mut() = sh;
        }
        "beveledges" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let th = (ev.f(p, "thickness").clamp(0.0, 0.5) * bw.min(bh)).max(1.0);
            let ang = ev.f(p, "angle").to_radians();
            let (lx, ly) = (ang.cos(), ang.sin());
            let amt = ev.f(p, "intensity");
            let lc = ev.color(p, "color");
            map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
                let (dl, dr, dt, db) = (x - bx, bx + bw - x, y - by, by + bh - y);
                let m = dl.min(dr).min(dt).min(db);
                if m >= th {
                    return c;
                }
                // the edge's outward normal
                let (nx, ny) = if m == dl { (-1.0, 0.0) } else if m == dr { (1.0, 0.0) } else if m == dt { (0.0, -1.0) } else { (0.0, 1.0) };
                let k = -(nx * lx + ny * ly) * amt * (1.0 - m / th).sqrt();
                if k >= 0.0 {
                    [c[0] + (lc.r - c[0]) * k, c[1] + (lc.g - c[1]) * k, c[2] + (lc.b - c[2]) * k, c[3]]
                } else {
                    [c[0] * (1.0 + k), c[1] * (1.0 + k), c[2] * (1.0 + k), c[3]]
                }
            });
        }
        "spotlight" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let size = (ev.f(p, "size") * s).max(1.0);
            let feather = (ev.f(p, "feather") * s).max(0.5);
            let (inten, dark) = (ev.f(p, "intensity"), ev.f(p, "darkness").clamp(0.0, 1.0));
            let col = ev.color(p, "color");
            let asp = ev.f(p, "aspect").max(0.05);
            map_px(lb.pm.make_mut(), ox, oy, |x, y, cc| {
                let (dx, dy) = ((x - ccx) / asp.sqrt(), (y - ccy) * asp.sqrt());
                let d = (dx * dx + dy * dy).sqrt();
                let k = 1.0 - smoothstep(size, size + feather, d);
                let f = (1.0 - dark) + dark * k;
                [cc[0] * f + col.r * inten * k, cc[1] * f + col.g * inten * k, cc[2] * f + col.b * inten * k, cc[3]]
            });
        }
        // ------------------------------------------------------------ stylize
        "cartoon" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let mut sm = pm.clone();
            blur_pixmap(&mut sm, (ev.f(p, "detail") * s / 2.0).max(0.3), 0);
            let steps = ev.f(p, "steps").clamp(2.0, 16.0);
            let edge = ev.f(p, "edge").clamp(0.001, 1.0);
            let ew = (ev.f(p, "edgeWidth") * s).max(0.5);
            let ec = ev.color(p, "edgeColor");
            let amt = ev.f(p, "amount").clamp(0.0, 1.0);
            let sd = sm.data().to_vec();
            let lum: Vec<f32> = sd.chunks_exact(4).map(|px| luma(px[0] as f32, px[1] as f32, px[2] as f32) / 255.0).collect();
            let at = |x: i32, y: i32| lum[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
            let src = pm.data().to_vec();
            let r = ew.round().max(1.0) as i32;
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                let y = y as i32;
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let o = &mut row[x as usize * 4..x as usize * 4 + 4];
                    if src[i + 3] == 0 {
                        continue;
                    }
                    let c = straight(&sd[i..i + 4]);
                    let l = luma(c[0], c[1], c[2]).max(1e-4);
                    let q = ((l * steps).floor() + 0.5) / steps;
                    let k = q / l;
                    let gx = at(x + r, y) - at(x - r, y);
                    let gy = at(x, y + r) - at(x, y - r);
                    let e = smoothstep(edge * 0.5, edge, (gx * gx + gy * gy).sqrt());
                    let orig = straight(&src[i..i + 4]);
                    let mut out = [0f32; 3];
                    for ch in 0..3 {
                        let toon = (c[ch] * k) * (1.0 - e) + ec.at(ch) * e;
                        out[ch] = orig[ch] + (toon - orig[ch]) * amt;
                    }
                    put(o, out[0], out[1], out[2], orig[3]);
                }
            });
        }
        "brushstrokes" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let len = (ev.f(p, "length") * s).max(1.0);
            let cell = (ev.f(p, "size") * s).max(1.0);
            let base = ev.f(p, "angle").to_radians();
            let rnd_k = ev.f(p, "random");
            let amt = ev.f(p, "amount").clamp(0.0, 1.0);
            let src = pm.data().to_vec();
            let n = 7;
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (cxi, cyi) = ((x as f32 / cell) as u32, (y as f32 / cell) as u32);
                    let a = base + (rnd(cxi, cyi, 77) - 0.5) * PI * rnd_k;
                    let (dx, dy) = (a.cos() * len / n as f32, a.sin() * len / n as f32);
                    let mut acc = [0f32; 4];
                    for k in -(n / 2)..=(n / 2) {
                        let sp = sample(&src, w, h, x as f32 + 0.5 + dx * k as f32, y as f32 + 0.5 + dy * k as f32);
                        for c in 0..4 {
                            acc[c] += sp[c];
                        }
                    }
                    let cnt = (n / 2 * 2 + 1) as f32;
                    let i = (y * w as usize + x) * 4;
                    for c in 0..4 {
                        row[x * 4 + c] = (src[i + c] as f32 * (1.0 - amt) + acc[c] / cnt * amt + 0.5).min(255.0) as u8;
                    }
                }
            });
            pixel::fix_premul(pm.data_mut());
        }
        "roughen" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let border = (ev.f(p, "border") * s).max(0.5);
            let sharp = ev.f(p, "sharpness").max(0.05);
            let sc = (ev.f(p, "scale") * s).max(1.0);
            let oct = ev.f(p, "complexity");
            let z = ev.f(p, "evolution") / 360.0;
            let ty = ev.str(p, "type");
            let col = ev.color(p, "color");
            let seed = cx.seed as u32;
            let alpha: Vec<u8> = pm.data().chunks_exact(4).map(|px| px[3]).collect();
            let mut soft = alpha.clone();
            blur_mask(&mut soft, w, h, border / 2.0);
            let kind = if ty == "spiky" { Kind::Ridged } else { Kind::Turbulent };
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let a = soft[y * w + x] as f32 / 255.0;
                    let n = fbm((x as i32 + ox) as f32 / sc, (y as i32 + oy) as f32 / sc, z, oct, kind, seed) - 0.5;
                    let edge = ((a - 0.5 + n * 0.9) * sharp * 4.0 + 0.5).clamp(0.0, 1.0);
                    let c = straight(o);
                    let near = (1.0 - (a * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
                    let (r, g, b) = if ty == "rusty" || ty == "roughencolor" { (c[0] + (col.r - c[0]) * near, c[1] + (col.g - c[1]) * near, c[2] + (col.b - c[2]) * near) } else { (c[0], c[1], c[2]) };
                    let keep = if ty == "cut" { if edge > 0.5 { 1.0 } else { 0.0 } } else { edge };
                    put(o, r, g, b, c[3] * keep);
                }
            });
        }
        "scatter" => {
            let amt = ev.f(p, "amount") * s;
            let grain = ev.str(p, "grain");
            let seed = cx.seed ^ if ev.bool(p, "animated") { cx.frame as u64 * 0x51ED } else { 0 };
            remap_out(lb, |x, y| {
                let (ix, iy) = (x as u32, y as u32);
                let dx = if grain == "v" { 0.0 } else { (rnd(ix, iy, seed) - 0.5) * 2.0 * amt };
                let dy = if grain == "h" { 0.0 } else { (rnd(ix, iy, seed ^ 0xABCD) - 0.5) * 2.0 * amt };
                Some((x + dx, y + dy))
            });
        }
        "glass" => bump_light(lb, ev, p, s, true),
        "plastic" => bump_light(lb, ev, p, s, false),
        "hextile" => {
            let size = (ev.f(p, "size") * s).max(2.0);
            let rot = ev.f(p, "rotation").to_radians();
            let gap = ev.f(p, "border") * s;
            let bc = ev.color(p, "borderColor");
            let (sn, cs) = rot.sin_cos();
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let pm = lb.pm.make_mut();
            let sq3 = 3f32.sqrt();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (gx, gy) = (x as f32 + 0.5 + ox as f32, y as f32 + 0.5 + oy as f32);
                    let (u, v) = (gx * cs + gy * sn, -gx * sn + gy * cs);
                    // axial hex coordinates, rounded to the nearest hex
                    let q = (sq3 / 3.0 * u - v / 3.0) / size;
                    let r = (2.0 / 3.0 * v) / size;
                    let (xc, zc) = (q, r);
                    let yc = -xc - zc;
                    let (mut rx, mut ry, mut rz) = (xc.round(), yc.round(), zc.round());
                    let (dx, dy, dz) = ((rx - xc).abs(), (ry - yc).abs(), (rz - zc).abs());
                    if dx > dy && dx > dz {
                        rx = -ry - rz;
                    } else if dy > dz {
                        ry = -rx - rz;
                    } else {
                        rz = -rx - ry;
                    }
                    let _ = ry;
                    let hu = size * (sq3 * rx + sq3 / 2.0 * rz);
                    let hv = size * (1.5 * rz);
                    let (hx, hy) = (hu * cs - hv * sn, hu * sn + hv * cs);
                    let o = &mut row[x * 4..x * 4 + 4];
                    let dist = ((gx - hx).powi(2) + (gy - hy).powi(2)).sqrt();
                    if gap > 0.0 && dist > size * 0.866 - gap {
                        put(o, bc.r, bc.g, bc.b, bc.a * o[3] as f32 / 255.0);
                        continue;
                    }
                    let sp = sample(sd, w, h, hx - ox as f32, hy - oy as f32);
                    for c in 0..4 {
                        o[c] = (sp[c] + 0.5).min(255.0) as u8;
                    }
                }
            });
            pixel::fix_premul(pm.data_mut());
        }
        "thresholdrgb" => {
            let t = ["red", "green", "blue"].map(|k| ev.f(p, k));
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| [if c[0] >= t[0] { 1.0 } else { 0.0 }, if c[1] >= t[1] { 1.0 } else { 0.0 }, if c[2] >= t[2] { 1.0 } else { 0.0 }, c[3]]);
        }
        "innerglow" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let col = ev.color(p, "color");
            let size = (ev.f(p, "size") * s).max(0.5);
            let op = ev.f(p, "opacity").clamp(0.0, 1.0);
            let center = ev.str(p, "source") == "center";
            let mut inv: Vec<u8> = pm.data().chunks_exact(4).map(|px| 255 - px[3]).collect();
            blur_mask(&mut inv, w, h, size / 2.0);
            pm.data_mut().par_chunks_mut(4).enumerate().for_each(|(i, o)| {
                if o[3] == 0 {
                    return;
                }
                let e = inv[i] as f32 / 255.0;
                let k = (if center { 1.0 - (e * 2.0).min(1.0) } else { (e * 2.0).min(1.0) }) * op * col.a;
                let c = straight(o);
                // screen the glow color in
                let scr = |a: f32, b: f32| 1.0 - (1.0 - a) * (1.0 - b * k);
                put(o, scr(c[0], col.r), scr(c[1], col.g), scr(c[2], col.b), c[3]);
            });
        }
        "satin" => {
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let col = ev.color(p, "color");
            let op = ev.f(p, "opacity").clamp(0.0, 1.0);
            let ang = ev.f(p, "angle").to_radians();
            let dist = ev.f(p, "distance") * s;
            let size = (ev.f(p, "size") * s / 2.0).max(0.3);
            let inv = ev.bool(p, "invert");
            let alpha: Vec<u8> = pm.data().chunks_exact(4).map(|px| px[3]).collect();
            let shifted = |dx: f32, dy: f32| -> Vec<u8> {
                let mut o = vec![0u8; w * h];
                for y in 0..h {
                    for x in 0..w {
                        let (sx, sy) = (x as f32 - dx, y as f32 - dy);
                        if sx >= 0.0 && sy >= 0.0 && (sx as usize) < w && (sy as usize) < h {
                            o[y * w + x] = alpha[sy as usize * w + sx as usize];
                        }
                    }
                }
                o
            };
            let (dx, dy) = (ang.cos() * dist, ang.sin() * dist);
            let mut a1 = shifted(dx, dy);
            let mut a2 = shifted(-dx, -dy);
            blur_mask(&mut a1, w, h, size);
            blur_mask(&mut a2, w, h, size);
            pm.data_mut().par_chunks_mut(4).enumerate().for_each(|(i, o)| {
                if o[3] == 0 {
                    return;
                }
                let d = (a1[i] as f32 - a2[i] as f32).abs() / 255.0;
                let k = (if inv { 1.0 - d } else { d }) * op * col.a;
                let c = straight(o);
                put(o, c[0] + (c[0] * col.r - c[0]) * k, c[1] + (c[1] * col.g - c[1]) * k, c[2] + (c[2] * col.b - c[2]) * k, c[3]);
            });
        }
        // ------------------------------------------------------------ transitions
        "cardwipe" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let comp_p = ev.f(p, "completion") / 100.0;
            let (rows, cols) = (ev.f(p, "rows").clamp(1.0, 100.0) as i32, ev.f(p, "cols").clamp(1.0, 100.0) as i32);
            let axis_y = ev.str(p, "axis") != "x";
            let order = ev.str(p, "order");
            let spread = ev.f(p, "spread").clamp(0.0, 0.95);
            let (cw, chh) = (bw / cols as f32, bh / rows as f32);
            let seed = cx.seed;
            remap_out(lb, |x, y| {
                let (u, v) = (x - bx, y - by);
                if u < 0.0 || v < 0.0 || u >= bw || v >= bh {
                    return None;
                }
                let (ci, ri) = ((u / cw) as i32, (v / chh) as i32);
                let rank = match order.as_str() {
                    "right" => (cols - 1 - ci) as f32 / cols.max(1) as f32,
                    "up" => (rows - 1 - ri) as f32 / rows.max(1) as f32,
                    "down" => ri as f32 / rows.max(1) as f32,
                    "random" => rnd(ci as u32, ri as u32, seed),
                    _ => ci as f32 / cols.max(1) as f32,
                };
                let t = ((comp_p - rank * spread) / (1.0 - spread)).clamp(0.0, 1.0);
                let k = (t * PI).cos();
                if k <= 0.0 {
                    return None;
                }
                let (ccx, ccy) = (bx + (ci as f32 + 0.5) * cw, by + (ri as f32 + 0.5) * chh);
                if axis_y {
                    let d = (x - ccx) / k;
                    if d.abs() > cw / 2.0 {
                        return None;
                    }
                    Some((ccx + d, y))
                } else {
                    let d = (y - ccy) / k;
                    if d.abs() > chh / 2.0 {
                        return None;
                    }
                    Some((x, ccy + d))
                }
            });
        }
        "gridwipe" => {
            let comp_p = ev.f(p, "completion") / 100.0;
            let size = (ev.f(p, "size") * s).max(2.0);
            let ang = ev.f(p, "angle").to_radians();
            let (dx, dy) = (ang.cos(), ang.sin());
            let (ow, oh) = (cx.out_w as f32, cx.out_h as f32);
            let span = ow * dx.abs() + oh * dy.abs();
            let base = if dx < 0.0 { ow * dx } else { 0.0 } + if dy < 0.0 { oh * dy } else { 0.0 };
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let (cxg, cyg) = (((gx / size).floor() + 0.5) * size, ((gy / size).floor() + 0.5) * size);
                    let pos = ((cxg * dx + cyg * dy) - base) / span.max(1.0);
                    let t = ((comp_p * 1.5 - pos * 0.5) * 2.0).clamp(0.0, 1.0);
                    let half = size / 2.0 * (1.0 - t);
                    if (gx - cxg).abs() > half || (gy - cyg).abs() > half {
                        row[x * 4..x * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
            });
        }
        "jaws" => {
            let comp_p = ev.f(p, "completion") / 100.0;
            let ang = ev.f(p, "angle").to_radians();
            let (dx, dy) = (ang.cos(), ang.sin());
            let teeth = (ev.f(p, "teeth") * s).max(2.0);
            let hgt = ev.f(p, "height") * s;
            let (ow, oh) = (cx.out_w as f32, cx.out_h as f32);
            let span = ow * dx.abs() + oh * dy.abs() + hgt * 2.0;
            let base = if dx < 0.0 { ow * dx } else { 0.0 } + if dy < 0.0 { oh * dy } else { 0.0 } - hgt;
            let edge = base + comp_p * span;
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let along = gx * dx + gy * dy;
                    let across = -gx * dy + gy * dx;
                    let saw = ((across / teeth).rem_euclid(1.0) * 2.0 - 1.0).abs() * hgt;
                    if along < edge + saw - hgt / 2.0 {
                        row[x * 4..x * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
            });
        }
        "lightwipe" => {
            let comp_p = ev.f(p, "completion") / 100.0;
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let inten = ev.f(p, "intensity");
            let col = ev.color(p, "color");
            let shape = ev.str(p, "shape");
            let (ow, oh) = (cx.out_w as f32, cx.out_h as f32);
            let maxr = ((ow / 2.0).powi(2) + (oh / 2.0).powi(2)).sqrt() * 1.2;
            let r = maxr * (1.0 - comp_p);
            let glow = (maxr * 0.08).max(4.0);
            map_px(lb.pm.make_mut(), ox, oy, |x, y, cc| {
                let (dx, dy) = (x - ccx, y - ccy);
                let d = match shape.as_str() {
                    "square" => dx.abs().max(dy.abs()),
                    "doors" => dx.abs(),
                    _ => (dx * dx + dy * dy).sqrt(),
                };
                if d > r {
                    return [cc[0], cc[1], cc[2], 0.0];
                }
                let k = (1.0 - (r - d) / glow).clamp(0.0, 1.0).powi(2) * inten * comp_p.min(0.98).max(0.02) * 4.0 * (1.0 - comp_p);
                [cc[0] + col.r * k, cc[1] + col.g * k, cc[2] + col.b * k, cc[3]]
            });
        }
        "linesweep" => {
            let comp_p = ev.f(p, "completion") / 100.0;
            let ang = ev.f(p, "angle").to_radians();
            let (dx, dy) = (ang.cos(), ang.sin());
            let th = (ev.f(p, "thickness") * s).max(1.0);
            let slant = ev.f(p, "slant").clamp(0.0, 1.0);
            let (ow, oh) = (cx.out_w as f32, cx.out_h as f32);
            let span = ow * dx.abs() + oh * dy.abs();
            let base = if dx < 0.0 { ow * dx } else { 0.0 } + if dy < 0.0 { oh * dy } else { 0.0 };
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w {
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let along = ((gx * dx + gy * dy) - base) / span.max(1.0);
                    let across = -gx * dy + gy * dx;
                    let stripe = (across / th).floor();
                    let off = if stripe as i64 % 2 == 0 { 0.0 } else { slant * 0.3 };
                    if along < comp_p * (1.0 + slant * 0.3) - off {
                        row[x * 4..x * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
            });
        }
        "blockload" => {
            let comp_p = (ev.f(p, "completion") / 100.0).clamp(0.0, 1.0);
            if comp_p >= 0.999 {
                return true;
            }
            let levels = ev.f(p, "blocks").clamp(1.0, 12.0);
            let size = 2f32.powf(levels * (1.0 - comp_p)).max(1.0) * s.max(0.1);
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data();
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (gx, gy) = (x as f32 + ox as f32, y as f32 + oy as f32);
                    let (cxb, cyb) = (((gx / size).floor() + 0.5) * size - ox as f32, ((gy / size).floor() + 0.5) * size - oy as f32);
                    let sp = sample(sd, w, h, cxb, cyb);
                    let o = &mut row[x * 4..x * 4 + 4];
                    for c in 0..4 {
                        o[c] = (sp[c] + 0.5).min(255.0) as u8;
                    }
                }
            });
            if comp_p <= 0.001 {
                for px in pm.data_mut().chunks_exact_mut(4) {
                    px.copy_from_slice(&[0, 0, 0, 0]);
                }
            }
        }
        // ------------------------------------------------------------ utility
        "growbounds" => {
            let px = (ev.f(p, "pixels") * s).ceil().max(0.0) as i32;
            if px > 0 {
                let r = lb.rect().pad(px).intersect(&IRect { x: -px, y: -px, w: cx.out_w + 2 * px, h: cx.out_h + 2 * px });
                lb.expand_to(r.union(&lb.rect()));
            }
        }
        // expression controls only hold values
        "slider" | "anglecontrol" | "checkbox" | "colorcontrol" | "point" | "point3d" | "dropdown" | "layercontrol" => {}
        _ => return false,
    }
    true
}

trait At {
    fn at(&self, i: usize) -> f32;
}

impl At for Color {
    fn at(&self, i: usize) -> f32 {
        match i {
            0 => self.r,
            1 => self.g,
            _ => self.b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_and_white_mixes_by_hue() {
        let w = [0.4, 0.6, 0.4, 0.6, 0.2, 0.8];
        assert!((bw_gray([1.0, 0.0, 0.0, 1.0], w) - 0.4).abs() < 1e-6);
        assert!((bw_gray([1.0, 1.0, 0.0, 1.0], w) - 0.6).abs() < 1e-6, "yellow");
        assert!((bw_gray([0.5, 0.5, 0.5, 1.0], w) - 0.5).abs() < 1e-6, "gray stays");
    }

    #[test]
    fn mls_keeps_unmoved_pins_and_follows_moved_ones() {
        let rest = [(0.0, 0.0), (100.0, 0.0), (50.0, 100.0)];
        let same = mls((30.0, 40.0), &rest, &rest, true);
        assert!((same.0 - 30.0).abs() < 1e-2 && (same.1 - 40.0).abs() < 1e-2);
        let moved = [(10.0, 0.0), (110.0, 0.0), (60.0, 100.0)];
        let t = mls((50.0, 50.0), &rest, &moved, true);
        assert!((t.0 - 60.0).abs() < 0.5 && (t.1 - 50.0).abs() < 0.5, "{t:?}");
    }

    #[test]
    fn median_removes_a_speck() {
        let mut p = vec![10u8; 25];
        p[12] = 250;
        let m = median_plane(&p, 5, 5, 1);
        assert_eq!(m[12], 10);
    }
}
