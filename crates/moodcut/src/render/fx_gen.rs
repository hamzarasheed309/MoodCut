//! Generators and simulations: particles (CC Particle World / Particle
//! Systems II), rainfall, snowfall, bubbles, star burst, lightning, beam,
//! light rays, light sweep, cell pattern, radio waves, circle, timecode and
//! numbers, plus the mask-path effects (Stroke with write-on, Vegas).
//!
//! Everything is a function of time, never of the previous frame: a particle
//! born at time b has a closed-form path, so any frame renders on its own
//! and scrubbing, previews and exports always agree.

use super::effects::{hash2, luma, smoothstep, FxCtx};
use super::eval::Ev;
use super::fx_ae::{put, straight};
use super::masks::LBounds;
use super::pixel::{self, blur_pixmap, new_pixmap, IRect, LayerBuf};
use crate::model::project::{Effect, Mask, Props};
use crate::model::schema;
use crate::model::value::Color;
use rayon::prelude::*;
use resvg::tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};
use std::f32::consts::PI;

fn rnd(a: u32, b: u32, seed: u64) -> f32 {
    (hash2(a, b, seed) & 0xffffff) as f32 / 16777216.0
}

fn frame(cx: &FxCtx) -> IRect {
    IRect { x: 0, y: 0, w: cx.out_w, h: cx.out_h }
}

/// Grows the buffer to the whole frame.
fn to_frame(lb: &mut LayerBuf, cx: &FxCtx) {
    lb.expand_to(frame(cx).union(&lb.rect()));
}

/// How a generated picture joins the layer.
#[derive(Clone, Copy, PartialEq)]
enum Paint2 {
    Over,
    Replace,
    Add,
}

fn paint_mode(s: &str) -> Paint2 {
    match s {
        "replace" | "alone" => Paint2::Replace,
        "add" | "glow" => Paint2::Add,
        _ => Paint2::Over,
    }
}

/// Joins `top` (same size and place as the buffer) onto the layer.
fn join(lb: &mut LayerBuf, top: &Pixmap, mode: Paint2) {
    let pm = lb.pm.make_mut();
    match mode {
        Paint2::Replace => *pm = top.clone(),
        Paint2::Over => pixel::src_over(pm, top, 0, 0, 1.0),
        Paint2::Add => {
            pm.data_mut().par_chunks_mut(4).zip(top.data().par_chunks(4)).for_each(|(d, s)| {
                for c in 0..4 {
                    d[c] = d[c].saturating_add(s[c]);
                }
                let a = d[3];
                for c in 0..3 {
                    d[c] = d[c].min(a);
                }
            });
        }
    }
}

/// Blends a straight color with coverage `k` (0..1) over a premultiplied pixel.
#[inline]
fn over_px(o: &mut [u8], c: [f32; 3], k: f32) {
    if k <= 0.0 {
        return;
    }
    let k = k.min(1.0);
    for i in 0..3 {
        o[i] = (c[i] * 255.0 * k + o[i] as f32 * (1.0 - k) + 0.5).min(255.0) as u8;
    }
    o[3] = (255.0 * k + o[3] as f32 * (1.0 - k) + 0.5).min(255.0) as u8;
}

/// Draws a shape centered at (x, y) whose coverage at an offset is `f(dx, dy)`, inside radius `r`.
fn splat(pm: &mut Pixmap, x: f32, y: f32, r: f32, c: [f32; 3], a: f32, f: impl Fn(f32, f32) -> f32) {
    if a <= 0.002 || r <= 0.0 {
        return;
    }
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x0, x1) = ((x - r - 1.0).floor().max(0.0) as i32, ((x + r + 1.0).ceil() as i32).min(w - 1));
    let (y0, y1) = ((y - r - 1.0).floor().max(0.0) as i32, ((y + r + 1.0).ceil() as i32).min(h - 1));
    if x0 > x1 || y0 > y1 {
        return;
    }
    let d = pm.data_mut();
    for py in y0..=y1 {
        for px in x0..=x1 {
            let k = f(px as f32 + 0.5 - x, py as f32 + 0.5 - y) * a;
            if k > 0.002 {
                let i = ((py * w + px) * 4) as usize;
                over_px(&mut d[i..i + 4], c, k);
            }
        }
    }
}

/// Coverage of a soft segment (capsule) from a to b, `half` wide, at p.
fn seg_cov(p: (f32, f32), a: (f32, f32), b: (f32, f32), half: f32, soft: f32) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let l2 = vx * vx + vy * vy;
    let t = if l2 > 1e-9 { (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (p.0 - (a.0 + vx * t), p.1 - (a.1 + vy * t));
    let d = (dx * dx + dy * dy).sqrt();
    let s = soft.max(0.5);
    1.0 - smoothstep(half - s * 0.5, half + s * 0.5, d)
}

/// Draws a soft segment.
fn line(pm: &mut Pixmap, a: (f32, f32), b: (f32, f32), half: f32, soft: f32, c: [f32; 3], alpha: f32) {
    let r = half + soft + 1.0;
    let (cxm, cym) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let reach = ((b.0 - a.0).abs().max((b.1 - a.1).abs())) / 2.0 + r;
    splat(pm, cxm, cym, reach, c, alpha, |dx, dy| seg_cov((cxm + dx, cym + dy), a, b, half, soft));
}

fn rgb(c: Color) -> [f32; 3] {
    [c.r, c.g, c.b]
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Coverage of a particle shape at an offset (r = radius).
fn shape_cov(kind: &str, dx: f32, dy: f32, r: f32, rot: f32) -> f32 {
    let d = (dx * dx + dy * dy).sqrt();
    let aa = |edge: f32, v: f32| 1.0 - smoothstep(edge - 0.75, edge + 0.75, v);
    match kind {
        "disc" => aa(r, d),
        "spark" => {
            let x = (d / r).min(1.0);
            ((1.0 - x * x).powi(2) + (1.0 - smoothstep(0.0, r * 0.3, d)) * 0.8).min(1.0)
        }
        "ring" => aa(r, d) * (1.0 - aa(r * 0.8, d)),
        "bubble" => {
            let rim = aa(r, d) * (1.0 - aa(r * 0.82, d));
            let (hx, hy) = (dx + r * 0.35, dy + r * 0.35);
            let hl = 1.0 - smoothstep(0.0, r * 0.22, (hx * hx + hy * hy).sqrt());
            (rim + 0.12 * aa(r, d) + hl).min(1.0)
        }
        "square" => {
            let (s, c) = rot.to_radians().sin_cos();
            let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
            aa(r, u.abs().max(v.abs()))
        }
        "star" => {
            let (s, c) = rot.to_radians().sin_cos();
            let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
            let a = v.atan2(u) + PI / 2.0;
            let seg = (a / (2.0 * PI / 5.0)).rem_euclid(1.0);
            let tri = (seg * 2.0 - 1.0).abs();
            let edge = r * (0.42 + 0.58 * tri);
            aa(edge, d)
        }
        // faded
        _ => {
            let x = (d / r).min(1.0);
            (1.0 - x * x).powi(2)
        }
    }
}

/// Particle birth times up to `t` from a (possibly animated) birth rate: the times
/// where the cumulative emission crosses each whole number, from `from` on.
fn births(ev: &Ev, p: &Props, t: f64, from: f64, cap: usize) -> Vec<(u32, f64)> {
    let animated = p.get("rate").is_some_and(|a| a.is_animated());
    let mut out = vec![];
    if !animated {
        let r = ev.num(p, "rate").max(0.0);
        if r <= 0.0 {
            return out;
        }
        let k0 = (from.max(0.0) * r).ceil() as u64;
        let k1 = (t.max(0.0) * r).floor() as u64;
        let k0 = k0.max(k1.saturating_sub(cap as u64));
        for k in k0..=k1 {
            out.push((k as u32, k as f64 / r));
        }
        return out;
    }
    let dt = 1.0 / 120.0;
    let mut acc = 0.0;
    let mut tau = 0.0;
    let mut k: u32 = 0;
    while tau < t {
        let r = ev.with_t(tau).num(p, "rate").max(0.0);
        let next = acc + r * dt;
        while (k as f64) < next {
            let bt = tau + ((k as f64 - acc) / (r * dt).max(1e-12)) * dt;
            if bt >= from && bt <= t {
                out.push((k, bt));
            }
            k += 1;
        }
        acc = next;
        tau += dt;
    }
    if out.len() > cap {
        out.drain(..out.len() - cap);
    }
    out
}

fn particles(ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) {
    let s = cx.scale;
    let t = ev.t;
    let life = ev.num(p, "life").max(0.01);
    let seed = (ev.num(p, "seed") as i64 as u64).wrapping_mul(0x9E3779B97F4A7C15) ^ cx.seed;
    let kind = ev.str(p, "type");
    let mode = paint_mode(&ev.str(p, "paint"));
    let (fade_in, fade_out) = (ev.num(p, "fadeIn").clamp(0.0, 1.0), ev.num(p, "fadeOut").clamp(0.0, 1.0));
    to_frame(lb, cx);
    let (ox, oy) = (lb.x as f32, lb.y as f32);
    let mut layer = new_pixmap(lb.w(), lb.h());
    let list = births(ev, p, t, t - life * 1.25, 30000);
    for (k, bt) in list {
        let r = |n: u32| rnd(k, n, seed) as f64;
        let lk = life * (0.8 + 0.4 * r(1));
        let age = t - bt;
        if age < 0.0 || age > lk {
            continue;
        }
        let eb = ev.with_t(bt);
        let pos = eb.vec(p, "pos");
        let (rx, ry) = (eb.num(p, "radiusX"), eb.num(p, "radiusY"));
        let (x0, y0) = (pos.0 + (r(2) - 0.5) * 2.0 * rx, pos.1 + (r(3) - 0.5) * 2.0 * ry);
        let speed = eb.num(p, "velocity") * (1.0 + (r(4) - 0.5) * 2.0 * eb.num(p, "velRandom"));
        let ang = (eb.num(p, "direction") + (r(5) - 0.5) * eb.num(p, "spread")).to_radians();
        let (vx, vy) = (speed * ang.sin(), -speed * ang.cos());
        let g = eb.num(p, "gravity");
        let wind = eb.vec(p, "wind");
        let (gx, gy) = (wind.0, g + wind.1);
        let drag = eb.num(p, "resistance") * 2.0;
        let at = |a: f64| -> (f64, f64) {
            if drag < 1e-4 {
                (x0 + vx * a + 0.5 * gx * a * a, y0 + vy * a + 0.5 * gy * a * a)
            } else {
                let e = (-drag * a).exp();
                (x0 + (vx - gx / drag) * (1.0 - e) / drag + gx * a / drag, y0 + (vy - gy / drag) * (1.0 - e) / drag + gy * a / drag)
            }
        };
        let (px, py) = at(age);
        let u = (age / lk) as f32;
        let ea = ev.with_t(t);
        let size = (ea.f(p, "size") + (ea.f(p, "endSize") - ea.f(p, "size")) * u) * (1.0 + (r(6) as f32 - 0.5) * 2.0 * ea.f(p, "sizeRandom"));
        let col = lerp3(rgb(ea.color(p, "color")), rgb(ea.color(p, "endColor")), u);
        let fi = if fade_in > 0.0 { smoothstep(0.0, fade_in as f32, u) } else { 1.0 };
        let fo = if fade_out > 0.0 { 1.0 - smoothstep(1.0 - fade_out as f32, 1.0, u) } else { 1.0 };
        let alpha = ea.f(p, "opacity") * fi * fo;
        let rot = ea.f(p, "spin") * age as f32 + r(7) as f32 * 360.0;
        let rad = (size * s / 2.0).max(0.4);
        let (sx, sy) = (px as f32 * s - ox, py as f32 * s - oy);
        if kind == "line" {
            let streak = ea.num(p, "streak").max(0.0);
            let (qx, qy) = at((age - streak).max(0.0));
            let (tx, ty) = (qx as f32 * s - ox, qy as f32 * s - oy);
            line(&mut layer, (tx, ty), (sx, sy), rad * 0.5, rad * 0.5, col, alpha);
        } else {
            let k = kind.as_str();
            splat(&mut layer, sx, sy, rad, col, alpha, |dx, dy| shape_cov(k, dx, dy, rad, rot));
        }
    }
    join(lb, &layer, mode);
}

/// Applies a generator. Returns false when `name` isn't one of this module's.
pub fn apply(name: &str, ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) -> bool {
    let s = cx.scale;
    let (ow, oh) = (cx.out_w as f32, cx.out_h as f32);
    let t = ev.t as f32;
    match name {
        "particles" => particles(ev, p, lb, cx),
        "rainfall" | "snowfall" | "bubbles" => {
            let n = ev.f(p, "amount").clamp(0.0, 20000.0) as u32;
            let seed = (ev.num(p, "seed") as i64 as u64).wrapping_mul(0x2545F4914F6CDD1D) ^ 0x51;
            let speed = ev.f(p, "speed") * s;
            let color = rgb(ev.color(p, "color"));
            let op = ev.f(p, "opacity");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut layer = new_pixmap(lb.w(), lb.h());
            match name {
                "rainfall" => {
                    let ang = ev.f(p, "angle").to_radians();
                    let len = ev.f(p, "length") * s;
                    let wid = (ev.f(p, "width") * s).max(0.4);
                    let depth = ev.f(p, "depth").clamp(0.0, 1.0);
                    let (dx, dy) = (ang.sin(), ang.cos());
                    let span = oh + len * 2.0 + ow * dx.abs();
                    for i in 0..n {
                        let d = 1.0 - depth * rnd(i, 3, seed);
                        let sp = speed * d;
                        let travel = (rnd(i, 1, seed) + t * sp / span).rem_euclid(1.0) * span - len;
                        let x0 = rnd(i, 2, seed) * (ow + oh * dx.abs()) - oh * dx.max(0.0);
                        let head = (x0 + dx * travel, dy * travel);
                        let tail = (head.0 - dx * len * d, head.1 - dy * len * d);
                        line(&mut layer, (tail.0 - ox, tail.1 - oy), (head.0 - ox, head.1 - oy), wid * d * 0.5, wid * 0.5, color, op * d);
                    }
                }
                "snowfall" => {
                    let size = ev.f(p, "size") * s;
                    let wig = ev.f(p, "wiggle") * s;
                    let wind = ev.f(p, "wind") * s;
                    let depth = ev.f(p, "depth").clamp(0.0, 1.0);
                    for i in 0..n {
                        let d = 1.0 - depth * rnd(i, 3, seed);
                        let r = (size * d / 2.0).max(0.4);
                        let span = oh + r * 4.0;
                        let y = (rnd(i, 1, seed) + t * speed * d / span).rem_euclid(1.0) * span - r * 2.0;
                        let x = (rnd(i, 2, seed) * ow + wind * d * t + wig * d * (t * (0.4 + rnd(i, 4, seed)) * 2.0 * PI + rnd(i, 5, seed) * 6.28).sin()).rem_euclid(ow + r * 4.0) - r * 2.0;
                        splat(&mut layer, x - ox, y - oy, r, color, op * (0.5 + 0.5 * d), |dx, dy| shape_cov("faded", dx, dy, r, 0.0));
                    }
                }
                _ => {
                    let size = ev.f(p, "size") * s;
                    let wob = ev.f(p, "wobble") * s;
                    for i in 0..n {
                        let r = (size * (0.5 + rnd(i, 3, seed)) / 2.0).max(1.0);
                        let span = oh + r * 4.0;
                        let y = oh + r * 2.0 - (rnd(i, 1, seed) + t * speed / span).rem_euclid(1.0) * span;
                        let x = rnd(i, 2, seed) * ow + wob * (t * 2.0 + rnd(i, 4, seed) * 6.28).sin();
                        splat(&mut layer, x - ox, y - oy, r, color, op, |dx, dy| shape_cov("bubble", dx, dy, r, 0.0));
                    }
                }
            }
            join(lb, &layer, Paint2::Over);
        }
        "starburst" => {
            let n = ev.f(p, "amount").clamp(0.0, 20000.0) as u32;
            let speed = ev.f(p, "speed");
            let size = ev.f(p, "size") * s;
            let streak = ev.f(p, "streak").clamp(0.0, 1.0);
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let color = rgb(ev.color(p, "color"));
            let seed = (ev.num(p, "seed") as i64 as u64).wrapping_mul(0x9E37) ^ 0x77;
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut layer = new_pixmap(lb.w(), lb.h());
            let reach = ow.max(oh) * 0.12;
            for i in 0..n {
                let (u, v) = ((rnd(i, 1, seed) - 0.5) * 2.0, (rnd(i, 2, seed) - 0.5) * 2.0);
                let z = (1.0 - (rnd(i, 3, seed) + t * speed).rem_euclid(1.0)).max(0.02);
                let z2 = (z + 0.06 * streak).min(1.0);
                let (x, y) = (ccx + u * reach / z, ccy + v * reach / z);
                let (x2, y2) = (ccx + u * reach / z2, ccy + v * reach / z2);
                let r = (size * (0.3 / z).sqrt()).clamp(0.3, size * 6.0);
                let a = smoothstep(1.0, 0.75, z);
                line(&mut layer, (x2 - ox, y2 - oy), (x - ox, y - oy), r * 0.5, r * 0.5, color, a);
            }
            join(lb, &layer, Paint2::Over);
        }
        "lightning" => {
            let (a, b) = (ev.vec(p, "from"), ev.vec(p, "to"));
            let (a, b) = ((a.0 as f32 * s, a.1 as f32 * s), (b.0 as f32 * s, b.1 as f32 * s));
            let rate = ev.f(p, "rate").max(0.01);
            let strike = (t * rate).floor() as u32;
            let seed = (ev.num(p, "seed") as i64 as u64).wrapping_mul(0x2545F491) ^ (strike as u64).wrapping_mul(0x9E3779B9);
            let detail = ev.f(p, "detail").clamp(1.0, 10.0) as u32;
            let chaos = ev.f(p, "chaos");
            let branches = ev.f(p, "branches").clamp(0.0, 1.0);
            let width = (ev.f(p, "width") * s).max(0.5);
            let glow = ev.f(p, "glow") * s;
            let (gcol, core) = (rgb(ev.color(p, "color")), rgb(ev.color(p, "core")));
            let flick = 1.0 - ev.f(p, "flicker").clamp(0.0, 1.0) * rnd(strike, 99, seed);
            let mode = paint_mode(&ev.str(p, "paint"));
            // midpoint displacement, then branches from random points of the main bolt
            let bolt = |a: (f32, f32), b: (f32, f32), levels: u32, sd: u64| -> Vec<(f32, f32)> {
                let mut pts = vec![a, b];
                for lv in 0..levels {
                    let mut next = vec![pts[0]];
                    for (i, w2) in pts.windows(2).enumerate() {
                        let (p0, p1) = (w2[0], w2[1]);
                        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
                        let len = (dx * dx + dy * dy).sqrt();
                        let off = (rnd(lv * 4096 + i as u32, 7, sd) - 0.5) * 2.0 * chaos * len;
                        let (nx, ny) = (-dy / len.max(1e-3), dx / len.max(1e-3));
                        next.push(((p0.0 + p1.0) / 2.0 + nx * off, (p0.1 + p1.1) / 2.0 + ny * off));
                        next.push(p1);
                    }
                    pts = next;
                }
                pts
            };
            let main = bolt(a, b, detail, seed);
            let mut paths = vec![(main.clone(), 1.0f32)];
            let nb = (main.len() as f32 * branches * 0.15) as u32;
            for k in 0..nb {
                let i = ((rnd(k, 11, seed) * (main.len() - 1) as f32) as usize).min(main.len() - 2);
                let p0 = main[i];
                let rest = main.len() - 1 - i;
                let (dx, dy) = (b.0 - p0.0, b.1 - p0.1);
                let turn = (rnd(k, 12, seed) - 0.5) * 1.4;
                let l = 0.25 + 0.3 * rnd(k, 13, seed);
                let (c, sn) = (turn.cos(), turn.sin());
                let end = (p0.0 + (dx * c - dy * sn) * l, p0.1 + (dx * sn + dy * c) * l);
                let lv = ((rest as f32).log2().max(1.0) as u32).min(detail);
                paths.push((bolt(p0, end, lv, seed ^ (k as u64 + 1) * 0x1234567), 0.55));
            }
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut cl = new_pixmap(lb.w(), lb.h());
            for (pts, k) in &paths {
                for w2 in pts.windows(2) {
                    line(&mut cl, (w2[0].0 - ox, w2[0].1 - oy), (w2[1].0 - ox, w2[1].1 - oy), width * k * 0.5, 1.0, core, flick);
                }
            }
            let mut out = cl.clone();
            if glow > 0.3 {
                let mut gl = cl.clone();
                for px in gl.data_mut().chunks_exact_mut(4) {
                    let a = px[3] as f32 / 255.0;
                    px[0] = (gcol[0] * a * 255.0) as u8;
                    px[1] = (gcol[1] * a * 255.0) as u8;
                    px[2] = (gcol[2] * a * 255.0) as u8;
                }
                blur_pixmap(&mut gl, glow / 2.0, 0);
                // a second, wider glow for the halo
                let mut wide = gl.clone();
                blur_pixmap(&mut wide, glow * 1.5, 0);
                out = gl;
                add_into(&mut out, &wide, 1.0);
                add_into(&mut out, &cl, 1.0);
            }
            join(lb, &out, if mode == Paint2::Over { Paint2::Add } else { mode });
        }
        "beam" => {
            let (a, b) = (ev.vec(p, "from"), ev.vec(p, "to"));
            let (a, b) = ((a.0 as f32 * s, a.1 as f32 * s), (b.0 as f32 * s, b.1 as f32 * s));
            let head = ev.f(p, "time").clamp(0.0, 1.0);
            let tail = (head - ev.f(p, "length")).clamp(0.0, 1.0);
            let at = |u: f32| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
            let (w0, w1) = (ev.f(p, "width") * s, ev.f(p, "endWidth") * s);
            let soft = ev.f(p, "soft").clamp(0.0, 1.0);
            let (col, core) = (rgb(ev.color(p, "color")), rgb(ev.color(p, "core")));
            let glow = ev.f(p, "glow") * s;
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut layer = new_pixmap(lb.w(), lb.h());
            if head - tail > 1e-4 {
                let n = 24;
                for i in 0..n {
                    let (u0, u1) = (tail + (head - tail) * i as f32 / n as f32, tail + (head - tail) * (i + 1) as f32 / n as f32);
                    let wdt = w0 + (w1 - w0) * (u0 + u1) / 2.0;
                    let (p0, p1) = (at(u0), at(u1));
                    let (p0, p1) = ((p0.0 - ox, p0.1 - oy), (p1.0 - ox, p1.1 - oy));
                    line(&mut layer, p0, p1, wdt / 2.0, wdt * soft, col, 1.0);
                    line(&mut layer, p0, p1, wdt * 0.2, wdt * 0.2, core, 1.0);
                }
            }
            if glow > 0.3 {
                let mut gl = layer.clone();
                blur_pixmap(&mut gl, glow / 2.0, 0);
                add_into(&mut gl, &layer, 1.0);
                layer = gl;
            }
            join(lb, &layer, Paint2::Add);
        }
        "lightrays" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let inten = ev.f(p, "intensity");
            let len = ev.f(p, "length").clamp(0.0, 1.0);
            let thr = ev.f(p, "threshold").clamp(0.0, 1.0);
            let tint = ev.color(p, "color");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let pm = lb.pm.make_mut();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            // the bright parts make the rays
            let mut bright = pm.clone();
            bright.data_mut().par_chunks_mut(4).for_each(|px| {
                let a = px[3] as f32 / 255.0;
                if a <= 0.0 {
                    return;
                }
                let l = luma(px[0] as f32, px[1] as f32, px[2] as f32) / 255.0 / a;
                let k = if thr > 0.0 { smoothstep(thr, (thr + 0.25).min(1.0), l) } else { 1.0 };
                for c in px.iter_mut() {
                    *c = (*c as f32 * k) as u8;
                }
            });
            let src = bright.data().to_vec();
            let n = 28;
            pm.data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w as usize {
                    let (gx, gy) = (x as f32 + 0.5 + ox, y as f32 + 0.5 + oy);
                    let (dx, dy) = ((ccx - gx) * len / n as f32, (ccy - gy) * len / n as f32);
                    let mut acc = [0f32; 4];
                    let mut wsum = 0.0;
                    for k in 0..n {
                        let wk = 1.0 - k as f32 / n as f32;
                        let sp = pixel::sample(&src, w, h, x as f32 + 0.5 + dx * k as f32, y as f32 + 0.5 + dy * k as f32);
                        for c in 0..4 {
                            acc[c] += sp[c] * wk;
                        }
                        wsum += wk;
                    }
                    let o = &mut row[x * 4..x * 4 + 4];
                    let (tr, tg, tb) = if tint.a > 0.0 { (tint.r, tint.g, tint.b) } else { (1.0, 1.0, 1.0) };
                    let add = [acc[0] / wsum * inten * tr, acc[1] / wsum * inten * tg, acc[2] / wsum * inten * tb, acc[3] / wsum * inten];
                    // screen the rays over the layer
                    for c in 0..4 {
                        let base = o[c] as f32;
                        o[c] = (base + add[c] * (1.0 - base / 255.0)).round().clamp(0.0, 255.0) as u8;
                    }
                    for c in 0..3 {
                        o[c] = o[c].min(o[3]);
                    }
                }
            });
        }
        "lightsweep" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let ang = ev.f(p, "angle").to_radians();
            let (nx, ny) = (ang.cos(), ang.sin());
            let wd = (ev.f(p, "width") * s).max(0.5);
            let soft = ev.f(p, "soft").clamp(0.0, 1.0);
            let inten = ev.f(p, "intensity");
            let col = ev.color(p, "color");
            let shape = ev.str(p, "shape");
            let (ox, oy) = (lb.x, lb.y);
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                let gy = (y as i32 + oy) as f32 + 0.5;
                for x in 0..w {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let gx = (x as i32 + ox) as f32 + 0.5;
                    let d = ((gx - ccx) * nx + (gy - ccy) * ny).abs();
                    let k = match shape.as_str() {
                        "linear" => (1.0 - d / wd).max(0.0),
                        "sharp" => 1.0 - smoothstep(wd * (1.0 - soft * 0.5) / 2.0, wd / 2.0 + 1.0, d),
                        _ => (-(d / wd).powi(2) * 3.0 * (1.5 - soft)).exp(),
                    } * inten
                        * col.a;
                    if k <= 0.002 {
                        continue;
                    }
                    let c0 = straight(o);
                    put(o, c0[0] + col.r * k, c0[1] + col.g * k, c0[2] + col.b * k, c0[3]);
                }
            });
        }
        "cellpattern" => {
            let ty = ev.str(p, "type");
            let size = (ev.f(p, "size") * s).max(2.0);
            let evo = ev.f(p, "evolution").to_radians();
            let (con, bri) = (ev.f(p, "contrast"), ev.f(p, "brightness"));
            let (c1, c2) = (ev.color(p, "c1"), ev.color(p, "c2"));
            let off = ev.vec(p, "offset");
            let inv = ev.bool(p, "invert");
            let amt = ev.f(p, "amount");
            let seed = (ev.num(p, "seed") as i64 as u64).wrapping_mul(0x9E3779B97F4A7C15);
            let (ox, oy) = (lb.x, lb.y);
            let pm = lb.pm.make_mut();
            let w = pm.width() as usize;
            pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let o = &mut row[x * 4..x * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let gx = ((x as i32 + ox) as f32 + 0.5 - off.0 as f32 * s) / size;
                    let gy = ((y as i32 + oy) as f32 + 0.5 - off.1 as f32 * s) / size;
                    let (ix, iy) = (gx.floor() as i32, gy.floor() as i32);
                    let (mut f1, mut f2, mut id) = (9.0f32, 9.0f32, (0i32, 0i32));
                    for j in -1..=1 {
                        for i in -1..=1 {
                            let (cx2, cy2) = (ix + i, iy + j);
                            let (hx, hy) = ((cx2 as i64 & 0xffff_ffff) as u32, (cy2 as i64 & 0xffff_ffff) as u32);
                            let ph = rnd(hx, hy, seed) * 6.2832 + evo;
                            let px = cx2 as f32 + 0.5 + 0.35 * ph.cos() * rnd(hx, hy, seed ^ 1);
                            let py = cy2 as f32 + 0.5 + 0.35 * ph.sin() * rnd(hx, hy, seed ^ 2);
                            let d = ((gx - px).powi(2) + (gy - py).powi(2)).sqrt();
                            if d < f1 {
                                f2 = f1;
                                f1 = d;
                                id = (cx2, cy2);
                            } else if d < f2 {
                                f2 = d;
                            }
                        }
                    }
                    let v = match ty.as_str() {
                        "crystals" => ((f2 - f1) * 2.0).min(1.0),
                        "plates" => rnd((id.0 as i64 & 0xffff_ffff) as u32, (id.1 as i64 & 0xffff_ffff) as u32, seed ^ 3),
                        "tubular" => 1.0 - ((f1 - 0.35).abs() * 4.0).min(1.0),
                        "static" => rnd((id.0 as i64 & 0xffff_ffff) as u32, (id.1 as i64 & 0xffff_ffff) as u32, seed ^ (evo * 100.0) as u64),
                        _ => (1.0 - f1 * 1.4).max(0.0),
                    };
                    let v = ((v - 0.5) * con + 0.5 + bri).clamp(0.0, 1.0);
                    let v = if inv { 1.0 - v } else { v };
                    let cc = c1.lerp(&c2, v);
                    let k = (amt * cc.a).clamp(0.0, 1.0);
                    let c0 = straight(o);
                    put(o, c0[0] + (cc.r - c0[0]) * k, c0[1] + (cc.g - c0[1]) * k, c0[2] + (cc.b - c0[2]) * k, c0[3]);
                }
            });
        }
        "radiowaves" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let freq = ev.f(p, "frequency").max(0.01);
            let speed = ev.f(p, "speed") * s;
            let wd = (ev.f(p, "width") * s).max(0.5);
            let life = ev.f(p, "life").max(0.01);
            let col = rgb(ev.color(p, "color"));
            let op = ev.f(p, "opacity");
            let shape = ev.str(p, "shape");
            let soft = ev.f(p, "soft").clamp(0.0, 1.0) * wd;
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut layer = new_pixmap(lb.w(), lb.h());
            let k1 = (t * freq).floor() as i32;
            let k0 = ((t - life) * freq).ceil().max(0.0) as i32;
            let w = layer.width() as usize;
            let rings: Vec<(f32, f32)> = (k0..=k1)
                .filter_map(|k| {
                    let age = t - k as f32 / freq;
                    (age >= 0.0 && age <= life).then(|| (speed * age, op * (1.0 - age / life)))
                })
                .collect();
            if !rings.is_empty() {
                layer.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..w {
                        let (dx, dy) = (x as f32 + 0.5 + ox - ccx, y as f32 + 0.5 + oy - ccy);
                        let d = match shape.as_str() {
                            "square" => dx.abs().max(dy.abs()),
                            "diamond" => dx.abs() + dy.abs(),
                            _ => (dx * dx + dy * dy).sqrt(),
                        };
                        let mut k = 0.0f32;
                        for (r, a) in &rings {
                            let e = 1.0 - smoothstep(wd / 2.0, wd / 2.0 + soft + 0.75, (d - r).abs());
                            k = k.max(e * a);
                        }
                        over_px(&mut row[x * 4..x * 4 + 4], col, k);
                    }
                });
            }
            join(lb, &layer, Paint2::Over);
        }
        "circle" => {
            let c = ev.vec(p, "center");
            let (ccx, ccy) = (c.0 as f32 * s, c.1 as f32 * s);
            let r = ev.f(p, "radius") * s;
            let th = ev.f(p, "thickness") * s;
            let fe = (ev.f(p, "feather") * s).max(0.75);
            let col = ev.color(p, "color");
            let inv = ev.bool(p, "invert");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let mut layer = new_pixmap(lb.w(), lb.h());
            let w = layer.width() as usize;
            layer.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                for x in 0..w {
                    let d = ((x as f32 + 0.5 + ox - ccx).powi(2) + (y as f32 + 0.5 + oy - ccy).powi(2)).sqrt();
                    let mut k = if th > 0.0 { 1.0 - smoothstep(th / 2.0 - fe / 2.0, th / 2.0 + fe / 2.0, (d - r).abs()) } else { 1.0 - smoothstep(r - fe / 2.0, r + fe / 2.0, d) };
                    if inv {
                        k = 1.0 - k;
                    }
                    over_px(&mut row[x * 4..x * 4 + 4], [col.r, col.g, col.b], k * col.a);
                }
            });
            join(lb, &layer, Paint2::Over);
        }
        "timecode" | "numbers" => {
            let text_s = if name == "timecode" {
                let fps = ev.x.fps.max(1.0);
                let comp_t = cx.frame as f64 / fps;
                let tt = (if ev.str(p, "source") == "layer" { ev.t } else { comp_t } + ev.num(p, "offset")).max(0.0);
                match ev.str(p, "format").as_str() {
                    "frames" => format!("{}", (tt * fps).round() as i64),
                    "seconds" => format!("{:.2}", tt),
                    "feet" => {
                        let f = (tt * fps).round() as i64;
                        format!("{}+{:02}", f / 16, f % 16)
                    }
                    _ => crate::model::time::fmt_tc(tt, fps),
                }
            } else {
                let v = ev.num(p, "value");
                let dec = ev.num(p, "decimals").clamp(0.0, 10.0) as usize;
                let mut n = format!("{:.*}", dec, v.abs());
                if ev.bool(p, "separators") {
                    let (int, frac) = n.split_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((n.clone(), String::new()));
                    let mut grouped = String::new();
                    for (i, ch) in int.chars().enumerate() {
                        if i > 0 && (int.len() - i) % 3 == 0 {
                            grouped.push(',');
                        }
                        grouped.push(ch);
                    }
                    n = grouped + &frac;
                }
                format!("{}{}{}{}", ev.str(p, "prefix"), if v < 0.0 { "-" } else { "" }, n, ev.str(p, "suffix"))
            };
            let size = ev.f(p, "size").max(1.0);
            let font = if name == "numbers" { ev.str(p, "font") } else { "Inter".to_string() };
            let st = super::text::TextStyle { family: font, weight: 600.0, italic: false, size, align: 1, line_h: 1.15, tracking: 0.0, box_w: 0.0, caps: false };
            let lay = super::text::layout(&text_s, &st);
            let Some(path) = lay.combined.clone() else { return true };
            let pos = ev.vec(p, "pos");
            to_frame(lb, cx);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let m = Transform::from_translate(pos.0 as f32 * s - ox, pos.1 as f32 * s - oy).pre_scale(s, s).pre_translate(-lay.w / 2.0, -lay.h / 2.0);
            let mut layer = new_pixmap(lb.w(), lb.h());
            if name == "timecode" {
                let bg = ev.color(p, "bg");
                if bg.a > 0.0 {
                    let pad = size * 0.25;
                    if let Some(r) = resvg::tiny_skia::Rect::from_xywh(-pad, -pad * 0.6, lay.w + pad * 2.0, lay.h + pad * 1.2) {
                        let mut paint = Paint { anti_alias: true, ..Default::default() };
                        let [r8, g8, b8, a8] = bg.to_u8();
                        paint.set_color_rgba8(r8, g8, b8, a8);
                        layer.fill_rect(r, &paint, m, None);
                    }
                }
            }
            let col = ev.color(p, "color");
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            let [r8, g8, b8, a8] = col.to_u8();
            paint.set_color_rgba8(r8, g8, b8, a8);
            layer.fill_path(&path, &paint, FillRule::Winding, m, None);
            join(lb, &layer, Paint2::Over);
        }
        _ => return false,
    }
    true
}

fn add_into(dst: &mut Pixmap, src: &Pixmap, k: f32) {
    dst.data_mut().par_chunks_mut(4).zip(src.data().par_chunks(4)).for_each(|(d, s)| {
        for c in 0..4 {
            d[c] = (d[c] as f32 + s[c] as f32 * k).min(255.0) as u8;
        }
        let a = d[3];
        for c in 0..3 {
            d[c] = d[c].min(a);
        }
    });
}

/// Polylines of a path (flattened curves), each with whether it closes.
fn flatten(path: &Path) -> Vec<(Vec<(f32, f32)>, bool)> {
    use resvg::tiny_skia::PathSegment;
    let mut out: Vec<(Vec<(f32, f32)>, bool)> = vec![];
    let mut cur: Vec<(f32, f32)> = vec![];
    let mut last = (0.0f32, 0.0f32);
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), false));
                }
                cur.clear();
                cur.push((p.x, p.y));
                last = (p.x, p.y);
            }
            PathSegment::LineTo(p) => {
                cur.push((p.x, p.y));
                last = (p.x, p.y);
            }
            PathSegment::QuadTo(c, p) => {
                for i in 1..=12 {
                    let t = i as f32 / 12.0;
                    let u = 1.0 - t;
                    cur.push((u * u * last.0 + 2.0 * u * t * c.x + t * t * p.x, u * u * last.1 + 2.0 * u * t * c.y + t * t * p.y));
                }
                last = (p.x, p.y);
            }
            PathSegment::CubicTo(c1, c2, p) => {
                for i in 1..=16 {
                    let t = i as f32 / 16.0;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    cur.push((a * last.0 + b * c1.x + c * c2.x + d * p.x, a * last.1 + b * c1.y + c * c2.y + d * p.y));
                }
                last = (p.x, p.y);
            }
            PathSegment::Close => {
                if let Some(&f) = cur.first() {
                    cur.push(f);
                }
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), true));
                }
                cur.clear();
            }
        }
    }
    if cur.len() > 1 {
        out.push((cur, false));
    }
    out
}

/// The part of a polyline between fractions `a` and `b` of its length.
fn trim(pts: &[(f32, f32)], a: f32, b: f32) -> Vec<(f32, f32)> {
    let lens: Vec<f32> = pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).collect();
    let total: f32 = lens.iter().sum();
    if total <= 0.0 || b <= a {
        return vec![];
    }
    let (sa, sb) = (a * total, b * total);
    let mut out = vec![];
    let mut acc = 0.0;
    for (i, l) in lens.iter().enumerate() {
        let (p0, p1) = (pts[i], pts[i + 1]);
        let (s0, s1) = (acc, acc + l);
        acc = s1;
        if s1 < sa || s0 > sb || *l <= 0.0 {
            continue;
        }
        let at = |sv: f32| {
            let t = ((sv - s0) / l).clamp(0.0, 1.0);
            (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t)
        };
        if out.is_empty() {
            out.push(at(sa.max(s0)));
        }
        out.push(at(sb.min(s1)));
    }
    out
}

/// Mask-path effects (Stroke with write-on, Vegas). `m` maps layer px to output px.
pub fn apply_masked(e: &Effect, lb: &mut LayerBuf, fcx: &FxCtx, masks: &[Mask], b: LBounds, m: Transform) {
    let Some(def) = schema::effect(&e.kind) else { return };
    let ev = fcx.ev.with_lists(&[def.params]);
    let p = &e.props;
    let s = fcx.scale;
    let which = ev.str(p, "path");
    let mev = fcx.ev.with_lists(&[schema::MASK]);
    let chosen: Vec<&Mask> = masks.iter().filter(|mk| mk.on && (which.is_empty() || mk.id.eq_ignore_ascii_case(&which)) && !schema::is_pixel_mask(&mk.kind)).collect();
    if chosen.is_empty() {
        return;
    }
    let pad = (ev.f(p, "width") * s * 2.0 + ev.f(p, "glow") * s * 2.0).ceil() as i32 + 4;
    let r = lb.rect().pad(pad).intersect(&IRect { x: -pad, y: -pad, w: fcx.out_w + 2 * pad, h: fcx.out_h + 2 * pad });
    lb.expand_to(r.union(&lb.rect()));
    let to_buf = Transform::from_translate(-lb.x as f32, -lb.y as f32).pre_concat(m);
    let mut layer = new_pixmap(lb.w(), lb.h());
    let col = ev.color(p, "color");
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    let [r8, g8, b8, a8] = col.to_u8();
    paint.set_color_rgba8(r8, g8, b8, a8);
    let width = (ev.f(p, "width") * s).max(0.3);
    for mk in chosen {
        let Some(path) = super::masks::mask_path(mk, &mev, b) else { continue };
        let Some(path) = path.transform(to_buf) else { continue };
        let polys = flatten(&path);
        if e.kind == "vegas" {
            let segs = ev.f(p, "segments").clamp(1.0, 500.0);
            let share = ev.f(p, "length").clamp(0.01, 1.0);
            let rot = ev.f(p, "rotation") / 360.0;
            for (pts, _) in &polys {
                let total: f32 = pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum();
                if total <= 0.0 {
                    continue;
                }
                let period = total / segs;
                let Some(pb) = poly_path(pts) else { continue };
                let dash = StrokeDash::new(vec![(period * share).max(0.5), (period * (1.0 - share)).max(0.5)], (rot * total).rem_euclid(total));
                let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, dash, ..Default::default() };
                layer.stroke_path(&pb, &paint, &stroke, Transform::identity(), None);
            }
        } else {
            let (a, bb) = ((ev.f(p, "start") / 100.0).clamp(0.0, 1.0), (ev.f(p, "end") / 100.0).clamp(0.0, 1.0));
            let dash_spec: Vec<f32> = ev.str(p, "dash").split(',').filter_map(|v| v.trim().parse::<f32>().ok()).map(|v| (v * s).max(0.5)).collect();
            for (pts, _) in &polys {
                let part = trim(pts, a.min(bb), a.max(bb));
                let Some(pb) = poly_path(&part) else { continue };
                let dash = if dash_spec.len() >= 2 { StrokeDash::new(dash_spec.clone(), 0.0) } else { None };
                let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, dash, ..Default::default() };
                layer.stroke_path(&pb, &paint, &stroke, Transform::identity(), None);
            }
            let hard = ev.f(p, "hardness").clamp(0.0, 1.0);
            if hard < 0.99 {
                blur_pixmap(&mut layer, width * (1.0 - hard) / 2.0, 0);
            }
        }
    }
    if e.kind == "vegas" {
        let glow = ev.f(p, "glow") * s;
        if glow > 0.3 {
            let mut gl = layer.clone();
            blur_pixmap(&mut gl, glow / 2.0, 0);
            add_into(&mut layer, &gl, 1.0);
        }
    }
    match ev.str(p, "paint").as_str() {
        "reveal" => {
            // the layer shows only under the stroke
            let pm = lb.pm.make_mut();
            pm.data_mut().par_chunks_mut(4).zip(layer.data().par_chunks(4)).for_each(|(d, sv)| {
                let k = sv[3] as f32 / 255.0;
                for c in d.iter_mut() {
                    *c = (*c as f32 * k + 0.5) as u8;
                }
            });
        }
        "alone" => *lb.pm.make_mut() = layer,
        _ => pixel::src_over(lb.pm.make_mut(), &layer, 0, 0, 1.0),
    }
}

fn poly_path(pts: &[(f32, f32)]) -> Option<Path> {
    if pts.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for q in &pts[1..] {
        pb.line_to(q.0, q.1);
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_takes_the_middle() {
        let pts = vec![(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)];
        let t = trim(&pts, 0.25, 0.75);
        assert_eq!(t.first().copied(), Some((5.0, 0.0)));
        assert_eq!(t.last().copied(), Some((15.0, 0.0)));
    }

    #[test]
    fn star_and_disc_cover_their_centers() {
        for k in ["disc", "faded", "spark", "star", "square", "bubble"] {
            assert!(shape_cov(k, 0.0, 0.0, 10.0, 0.0) > 0.1, "{k}");
            assert!(shape_cov(k, 30.0, 0.0, 10.0, 0.0) < 0.01, "{k}");
        }
    }
}
