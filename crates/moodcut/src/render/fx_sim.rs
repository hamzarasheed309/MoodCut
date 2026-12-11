//! After Effects generators and simulations (MoodCut 1.6): Audio Spectrum and
//! Audio Waveform (from a layer's measured sound), Glue Gun, Threads, Ellipse,
//! Eyedropper Fill, Fractal (Mandelbrot / Julia), Paint Bucket, Scribble, brush
//! Write-on, Shatter, Card Dance, Caustics, Wave World, Ball Action, Pixel Polly,
//! Scatterize, Drizzle, Hair and Mr. Mercury. Every one is a function of the
//! layer's time, so a frame renders the same whenever it is asked for.

use super::effects::{hash2, luma, smoothstep, FxCtx};
use super::eval::Ev;
use super::fx_ae::{layer_box, map_px, put, straight, to_frame};
use super::noise::{fbm, Kind};
use super::pixel::{blur_mask, blur_pixmap, new_pixmap, sample, src_over, LayerBuf, Pm};
use crate::model::project::Props;
use crate::model::value::Color;
use rayon::prelude::*;
use resvg::tiny_skia::{FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pattern, Pixmap, Point, RadialGradient, SpreadMode, Stroke, Transform};
use std::f32::consts::PI;

fn rnd(i: u32, j: u32, seed: u64) -> f32 {
    (hash2(i, j, seed) & 0xffffff) as f32 / 16777216.0
}

fn paint_of(c: Color, a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8((c.r.clamp(0.0, 1.0) * 255.0) as u8, (c.g.clamp(0.0, 1.0) * 255.0) as u8, (c.b.clamp(0.0, 1.0) * 255.0) as u8, ((c.a * a).clamp(0.0, 1.0) * 255.0) as u8);
    p.anti_alias = true;
    p
}

fn sc(c: Color, k: f32) -> resvg::tiny_skia::Color {
    resvg::tiny_skia::Color::from_rgba(c.r.clamp(0.0, 1.0), c.g.clamp(0.0, 1.0), c.b.clamp(0.0, 1.0), (c.a * k).clamp(0.0, 1.0)).unwrap_or(resvg::tiny_skia::Color::WHITE)
}

/// A canvas covering the whole frame (and the layer): returns it and the output px -> canvas transform.
fn canvas(lb: &mut LayerBuf, cx: &FxCtx) -> (Pixmap, Transform) {
    to_frame(lb, cx);
    (new_pixmap(lb.w(), lb.h()), Transform::from_translate(-lb.x as f32, -lb.y as f32))
}

/// Puts what was drawn into the layer: over it, instead of it, or revealing it.
fn finish(lb: &mut LayerBuf, cv: Pixmap, mode: &str) {
    match mode {
        "replace" | "fillonly" => lb.pm = Pm::Owned(cv),
        "reveal" => {
            let a = cv.data();
            lb.pm.make_mut().data_mut().par_chunks_mut(4).enumerate().for_each(|(i, px)| {
                let k = a[i * 4 + 3] as f32 / 255.0;
                for c in px.iter_mut() {
                    *c = (*c as f32 * k).round() as u8;
                }
            });
        }
        _ => src_over(lb.pm.make_mut(), &cv, 0, 0, 1.0),
    }
}

/// Points along a straight segment or a circle, with the outward normal at each.
fn along(shape: &str, start: (f32, f32), end: (f32, f32), center: (f32, f32), radius: f32, n: usize) -> Vec<((f32, f32), (f32, f32))> {
    (0..n)
        .map(|i| {
            let k = (i as f32 + 0.5) / n as f32;
            if shape == "circle" {
                let a = k * 2.0 * PI - PI / 2.0;
                let (s, c) = a.sin_cos();
                ((center.0 + c * radius, center.1 + s * radius), (c, s))
            } else {
                let (dx, dy) = (end.0 - start.0, end.1 - start.1);
                let l = (dx * dx + dy * dy).sqrt().max(1e-3);
                ((start.0 + dx * k, start.1 + dy * k), (dy / l, -dx / l))
            }
        })
        .collect()
}

/// A layer's spectrum resampled to `n` bands between two frequencies (0..1, shaped for display).
fn bands(spec: &[f32], n: usize, f0: f32, f1: f32) -> Vec<f32> {
    let nb = spec.len().max(1);
    let (lo, hi) = (f0.max(20.0), f1.max(f0 + 1.0));
    (0..n)
        .map(|i| {
            let f = lo * (hi / lo).powf((i as f32 + 0.5) / n as f32);
            let b = ((f / 30.0).max(1e-3).ln() / (16000.0f32 / 30.0).ln() * nb as f32 - 0.5).clamp(0.0, nb as f32 - 1.0);
            let (i0, t) = (b.floor() as usize, b - b.floor());
            let v = spec[i0] * (1.0 - t) + spec[(i0 + 1).min(nb - 1)] * t;
            ((v - 0.3) / 0.7).clamp(0.0, 1.0).powf(1.3)
        })
        .collect()
}

/// Pieces of a layer box for Shatter and Pixel Polly: polygons in output px.
fn pieces(pattern: &str, bx: f32, by: f32, bw: f32, bh: f32, size: f32, seed: u64) -> Vec<Vec<(f32, f32)>> {
    let (nx, ny) = (((bw / size).ceil() as usize).clamp(1, 120), ((bh / size).ceil() as usize).clamp(1, 120));
    let (cw, ch) = (bw / nx as f32, bh / ny as f32);
    let jit = |i: usize, j: usize| {
        let edge = i == 0 || j == 0 || i == nx || j == ny;
        let k = if pattern == "glass" && !edge { 0.38 } else { 0.0 };
        (bx + (i as f32 + (rnd(i as u32, j as u32, seed) - 0.5) * k) * cw, by + (j as f32 + (rnd(j as u32, i as u32 + 991, seed) - 0.5) * k) * ch)
    };
    let mut out = vec![];
    for j in 0..ny {
        for i in 0..nx {
            match pattern {
                "squares" => out.push(vec![jit(i, j), jit(i + 1, j), jit(i + 1, j + 1), jit(i, j + 1)]),
                "bricks" => {
                    let off = if j % 2 == 1 { cw / 2.0 } else { 0.0 };
                    let x0 = (bx + i as f32 * cw - off).max(bx);
                    let x1 = (bx + (i + 1) as f32 * cw - off).min(bx + bw);
                    out.push(vec![(x0, by + j as f32 * ch), (x1, by + j as f32 * ch), (x1, by + (j + 1) as f32 * ch), (x0, by + (j + 1) as f32 * ch)]);
                    if j % 2 == 1 && i == nx - 1 {
                        let x0 = bx + bw - off;
                        out.push(vec![(x0, by + j as f32 * ch), (bx + bw, by + j as f32 * ch), (bx + bw, by + (j + 1) as f32 * ch), (x0, by + (j + 1) as f32 * ch)]);
                    }
                }
                _ => {
                    let (a, b, c, d) = (jit(i, j), jit(i + 1, j), jit(i + 1, j + 1), jit(i, j + 1));
                    if (i + j) % 2 == 0 {
                        out.push(vec![a, b, c]);
                        out.push(vec![a, c, d]);
                    } else {
                        out.push(vec![a, b, d]);
                        out.push(vec![b, c, d]);
                    }
                }
            }
        }
    }
    out
}

/// Draws pieces of `src` (placed at its output offset) moved by `mv(index, centroid) ->
/// (dx, dy, rotation rad, squash 0..1)`; unmoved pieces are drawn in place.
fn draw_pieces(src: &LayerBuf, cv: &mut Pixmap, ct: Transform, polys: &[Vec<(f32, f32)>], depth: f32, mv: impl Fn(usize, (f32, f32)) -> Option<(f32, f32, f32, f32)>) {
    let pat_t = Transform::from_translate(src.x as f32, src.y as f32);
    for (k, poly) in polys.iter().enumerate() {
        let n = poly.len() as f32;
        let c = (poly.iter().map(|p| p.0).sum::<f32>() / n, poly.iter().map(|p| p.1).sum::<f32>() / n);
        let Some((dx, dy, rot, squash)) = mv(k, c) else { continue };
        let mut pb = PathBuilder::new();
        pb.move_to(poly[0].0, poly[0].1);
        for p in &poly[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        let Some(path) = pb.finish() else { continue };
        let m = Transform::from_translate(c.0 + dx, c.1 + dy).pre_rotate(rot.to_degrees()).pre_scale(squash.max(0.02), 1.0).pre_translate(-c.0, -c.1);
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.shader = Pattern::new(src.pm.get().as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0, pat_t);
        let t = ct.pre_concat(m);
        cv.fill_path(&path, &paint, FillRule::Winding, t, None);
        if depth > 0.0 && squash < 0.999 {
            let shade = Paint { anti_alias: true, ..paint_of(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, (1.0 - squash) * depth) };
            cv.fill_path(&path, &shade, FillRule::Winding, t, None);
        }
    }
}

pub fn apply(name: &str, ev: &Ev, p: &Props, lb: &mut LayerBuf, cx: &FxCtx) -> bool {
    let s = cx.scale;
    let t = ev.t as f32;
    let pt = |k: &str| {
        let v = ev.vec(p, k);
        (v.0 as f32 * s, v.1 as f32 * s)
    };
    match name {
        // ---------------------------------------------------------- audio
        "audiospectrum" => {
            let layer = ev.str(p, "audio");
            let n = (ev.num(p, "bands").round() as usize).clamp(4, 256);
            let avg = ev.num(p, "avg");
            let spec = cx.env.and_then(|e| e.spectrum(layer.trim(), avg));
            let mode = ev.str(p, "paint");
            let (mut cv, ct) = canvas(lb, cx);
            if let Some(spec) = spec {
                let vals = bands(&spec, n, ev.f(p, "startFreq"), ev.f(p, "endFreq"));
                let shape = ev.str(p, "shape");
                let pos = along(&shape, pt("start"), pt("end"), pt("center"), ev.f(p, "radius") * s, n);
                let hmax = ev.f(p, "height") * s;
                let th = (ev.f(p, "thickness") * s).max(0.5);
                let (c1, c2) = (ev.color(p, "color"), ev.color(p, "color2"));
                let side = ev.str(p, "side");
                let display = ev.str(p, "display");
                let (sa, sb) = match side.as_str() {
                    "b" => (0.0, 1.0),
                    "ab" => (0.5, 0.5),
                    _ => (1.0, 0.0),
                };
                let tips: Vec<((f32, f32), (f32, f32))> = pos
                    .iter()
                    .zip(&vals)
                    .map(|((q, nn), v)| {
                        let hh = v * hmax;
                        ((q.0 + nn.0 * hh * sa, q.1 + nn.1 * hh * sa), (q.0 - nn.0 * hh * sb, q.1 - nn.1 * hh * sb))
                    })
                    .collect();
                match display.as_str() {
                    "lines" => {
                        for which in [0, 1] {
                            if (which == 0 && sa == 0.0) || (which == 1 && sb == 0.0) {
                                continue;
                            }
                            let mut pb = PathBuilder::new();
                            for (i, tp) in tips.iter().enumerate() {
                                let q = if which == 0 { tp.0 } else { tp.1 };
                                if i == 0 { pb.move_to(q.0, q.1) } else { pb.line_to(q.0, q.1) }
                            }
                            if shape == "circle" {
                                pb.close();
                            }
                            if let Some(path) = pb.finish() {
                                cv.stroke_path(&path, &paint_of(c1, 1.0), &Stroke { width: th, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, ct, None);
                            }
                        }
                    }
                    "dots" => {
                        for tp in &tips {
                            for q in [tp.0, tp.1] {
                                if let Some(path) = PathBuilder::from_circle(q.0, q.1, th / 2.0) {
                                    cv.fill_path(&path, &paint_of(c1, 1.0), FillRule::Winding, ct, None);
                                }
                            }
                        }
                    }
                    _ => {
                        for tp in &tips {
                            let (a, b) = tp;
                            if ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() < 0.5 {
                                continue;
                            }
                            let mut pb = PathBuilder::new();
                            pb.move_to(b.0, b.1);
                            pb.line_to(a.0, a.1);
                            let Some(path) = pb.finish() else { continue };
                            let mut paint = paint_of(c1, 1.0);
                            let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                            let stops = if sa > 0.0 && sb > 0.0 { vec![GradientStop::new(0.0, sc(c2, 1.0)), GradientStop::new(0.5, sc(c1, 1.0)), GradientStop::new(1.0, sc(c2, 1.0))] } else { vec![GradientStop::new(0.0, sc(c1, 1.0)), GradientStop::new(1.0, sc(c2, 1.0))] };
                            let _ = mid;
                            if let Some(sh) = LinearGradient::new(Point::from_xy(b.0, b.1), Point::from_xy(a.0, a.1), stops, SpreadMode::Pad, Transform::identity()) {
                                paint.shader = sh;
                            }
                            cv.stroke_path(&path, &paint, &Stroke { width: th, line_cap: LineCap::Butt, ..Default::default() }, ct, None);
                        }
                    }
                }
                let soft = ev.f(p, "soft");
                if soft > 0.01 {
                    blur_pixmap(&mut cv, soft * th, 0);
                }
            }
            finish(lb, cv, &mode);
        }
        "audiowaveform" => {
            let layer = ev.str(p, "audio");
            let n = (ev.num(p, "samples").round() as usize).clamp(8, 2000);
            let wave = cx.env.and_then(|e| e.waveform(layer.trim(), ev.num(p, "span"), n));
            let mode = ev.str(p, "paint");
            let (mut cv, ct) = canvas(lb, cx);
            if let Some(wave) = wave {
                let shape = ev.str(p, "shape");
                let pos = along(&shape, pt("start"), pt("end"), pt("center"), ev.f(p, "radius") * s, n);
                let hmax = ev.f(p, "height") * s;
                let th = (ev.f(p, "thickness") * s).max(0.5);
                let col = ev.color(p, "color");
                let display = ev.str(p, "display");
                let paint = paint_of(col, 1.0);
                match display.as_str() {
                    "bars" => {
                        for ((q, nn), (lo, hi)) in pos.iter().zip(&wave) {
                            let mut pb = PathBuilder::new();
                            pb.move_to(q.0 + nn.0 * hi * hmax, q.1 + nn.1 * hi * hmax);
                            pb.line_to(q.0 + nn.0 * lo * hmax - nn.0 * 0.5, q.1 + nn.1 * lo * hmax - nn.1 * 0.5);
                            if let Some(path) = pb.finish() {
                                cv.stroke_path(&path, &paint, &Stroke { width: th, line_cap: LineCap::Round, ..Default::default() }, ct, None);
                            }
                        }
                    }
                    "dots" => {
                        for ((q, nn), (lo, hi)) in pos.iter().zip(&wave) {
                            for v in [*lo, *hi] {
                                if let Some(path) = PathBuilder::from_circle(q.0 + nn.0 * v * hmax, q.1 + nn.1 * v * hmax, th / 2.0) {
                                    cv.fill_path(&path, &paint, FillRule::Winding, ct, None);
                                }
                            }
                        }
                    }
                    _ => {
                        let mut pb = PathBuilder::new();
                        for (i, ((q, nn), (lo, hi))) in pos.iter().zip(&wave).enumerate() {
                            let v = if i % 2 == 0 { *hi } else { *lo };
                            let (x, y) = (q.0 + nn.0 * v * hmax, q.1 + nn.1 * v * hmax);
                            if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                        }
                        if shape == "circle" {
                            pb.close();
                        }
                        if let Some(path) = pb.finish() {
                            cv.stroke_path(&path, &paint, &Stroke { width: th, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, ct, None);
                        }
                    }
                }
            }
            finish(lb, cv, &mode);
        }
        // ---------------------------------------------------------- generators
        "gluegun" => {
            let (a, b) = (pt("start"), pt("end"));
            let len = (ev.f(p, "length") / 100.0).clamp(0.0, 1.0);
            if len <= 0.0 {
                return true;
            }
            let size = ev.f(p, "size") * s;
            let wig = ev.f(p, "wiggle") * s;
            let col = ev.color(p, "color");
            let refl = ev.f(p, "reflection");
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = (dx * dx + dy * dy).sqrt().max(1.0);
            let nn = (-dy / l, dx / l);
            let steps = 64;
            let pts: Vec<(f32, f32)> = (0..=steps)
                .map(|i| i as f32 / steps as f32 * len)
                .map(|k| {
                    let w = (fbm(k * 3.0, 0.5, 1.7, 2.0, Kind::Smooth, 3) - 0.5) * 2.0 * wig;
                    (a.0 + dx * k + nn.0 * w, a.1 + dy * k + nn.1 * w)
                })
                .collect();
            let (mut cv, ct) = canvas(lb, cx);
            let stroke = |cv: &mut Pixmap, off: f32, wdt: f32, c: Color, alpha: f32| {
                let mut pb = PathBuilder::new();
                for (i, q) in pts.iter().enumerate() {
                    let (x, y) = (q.0 - nn.0 * off, q.1 - nn.1 * off);
                    if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                }
                if let Some(path) = pb.finish() {
                    cv.stroke_path(&path, &paint_of(c, alpha), &Stroke { width: wdt.max(0.5), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, ct, None);
                }
            };
            let dark = Color { r: col.r * 0.55, g: col.g * 0.55, b: col.b * 0.55, a: 1.0 };
            stroke(&mut cv, -size * 0.06, size, dark, 1.0);
            stroke(&mut cv, 0.0, size * 0.86, col, 1.0);
            let light = Color { r: (col.r + 1.0) / 2.0, g: (col.g + 1.0) / 2.0, b: (col.b + 1.0) / 2.0, a: 1.0 };
            stroke(&mut cv, size * 0.16, size * 0.34, light, (0.6 * refl).min(1.0));
            stroke(&mut cv, size * 0.24, size * 0.1, Color::WHITE, (0.9 * refl).min(1.0));
            finish(lb, cv, "over");
        }
        "threads" => {
            let wd = (ev.f(p, "width") * s).max(2.0);
            let ov = ev.f(p, "overlaps").round().max(1.0);
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let cov = ev.f(p, "coverage");
            let shd = ev.f(p, "shadow");
            let (ox, oy) = (lb.x, lb.y);
            map_px(lb.pm.make_mut(), ox, oy, |x, y, c| {
                let (u, v) = (x * cs + y * sn, -x * sn + y * cs);
                let (iu, iv) = ((u / wd).floor(), (v / wd).floor());
                let (fu, fv) = (u / wd - iu, v / wd - iv);
                let in_u = (fu - 0.5).abs() < cov / 2.0;
                let in_v = (fv - 0.5).abs() < cov / 2.0;
                let over_u = ((iu + iv) / ov).floor() as i64 % 2 == 0;
                let (on, prof) = match (in_u, in_v) {
                    (true, true) => (true, if over_u { fu } else { fv }),
                    (true, false) => (true, fu),
                    (false, true) => (true, fv),
                    _ => (false, 0.0),
                };
                if !on {
                    return [c[0], c[1], c[2], 0.0];
                }
                let k = 1.0 - shd * (((prof - 0.5) / (cov / 2.0).max(1e-3)).powi(2)).min(1.0);
                [c[0] * k, c[1] * k, c[2] * k, c[3]]
            });
        }
        "ellipse" => {
            let c = pt("center");
            let (ew, eh) = ((ev.f(p, "width") * s / 2.0).max(0.5), (ev.f(p, "height") * s / 2.0).max(0.5));
            let th = ev.f(p, "thickness") * s;
            let (si, so) = (ev.f(p, "softIn") * s, ev.f(p, "softOut") * s);
            let (c1, c2) = (ev.color(p, "color"), ev.color(p, "color2"));
            let mode = ev.str(p, "paint");
            let (mut cv, _) = canvas(lb, cx);
            let (lx, ly) = (lb.x as f32, lb.y as f32);
            let w = cv.width() as usize;
            cv.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w {
                    let (x, y) = (xx as f32 + lx + 0.5 - c.0, yy as f32 + ly + 0.5 - c.1);
                    let r = ((x / ew).powi(2) + (y / eh).powi(2)).sqrt();
                    let d = (r - 1.0) * ew.min(eh);
                    let (a, k) = if th <= 0.0 {
                        (1.0 - smoothstep(0.0, so.max(0.5), d), 0.0)
                    } else {
                        let inner = smoothstep(-th - si.max(0.5), -th, d);
                        let outer = 1.0 - smoothstep(0.0, so.max(0.5), d);
                        (inner * outer, ((d + th) / th).clamp(0.0, 1.0))
                    };
                    if a <= 0.0 {
                        continue;
                    }
                    let col = [c1.r + (c2.r - c1.r) * k, c1.g + (c2.g - c1.g) * k, c1.b + (c2.b - c1.b) * k];
                    put(&mut row[xx * 4..xx * 4 + 4], col[0], col[1], col[2], a.clamp(0.0, 1.0));
                }
            });
            finish(lb, cv, &mode);
        }
        "eyedropperfill" => {
            let c = pt("point");
            let r = ev.f(p, "radius") * s;
            let how = ev.str(p, "sample");
            let amt = ev.f(p, "amount");
            let pm = lb.pm.get();
            let (w, h) = (pm.width() as i32, pm.height() as i32);
            let d = pm.data();
            let mut cols = vec![];
            let rr = r.max(0.0) as i32;
            for dy in -rr..=rr {
                for dx in -rr..=rr {
                    if (dx * dx + dy * dy) as f32 > r * r + 0.5 {
                        continue;
                    }
                    let (x, y) = (c.0 as i32 + dx - lb.x, c.1 as i32 + dy - lb.y);
                    if x < 0 || y < 0 || x >= w || y >= h {
                        continue;
                    }
                    let sp = straight(&d[((y * w + x) * 4) as usize..][..4]);
                    if sp[3] > 0.0 {
                        cols.push(sp);
                    }
                }
            }
            if cols.is_empty() {
                return true;
            }
            let pick = match how.as_str() {
                "brightest" => *cols.iter().max_by(|a, b| luma(a[0], a[1], a[2]).partial_cmp(&luma(b[0], b[1], b[2])).unwrap()).unwrap(),
                "darkest" => *cols.iter().min_by(|a, b| luma(a[0], a[1], a[2]).partial_cmp(&luma(b[0], b[1], b[2])).unwrap()).unwrap(),
                "point" => cols[cols.len() / 2],
                _ => {
                    let n = cols.len() as f32;
                    [cols.iter().map(|c| c[0]).sum::<f32>() / n, cols.iter().map(|c| c[1]).sum::<f32>() / n, cols.iter().map(|c| c[2]).sum::<f32>() / n, 1.0]
                }
            };
            let (ox, oy) = (lb.x, lb.y);
            map_px(lb.pm.make_mut(), ox, oy, |_, _, c| [c[0] + (pick[0] - c[0]) * amt, c[1] + (pick[1] - c[1]) * amt, c[2] + (pick[2] - c[2]) * amt, c[3]]);
        }
        "mandelbrot" => {
            let set = ev.str(p, "set");
            let center = ev.vec(p, "center");
            let zoom = ev.num(p, "zoom").max(1e-3);
            let jc = ev.vec(p, "c");
            let iters = (ev.num(p, "iterations").round() as u32).clamp(16, 2000);
            let cyc = ev.f(p, "cycle");
            let off = ev.f(p, "offset");
            let (c1, c2) = (ev.color(p, "color"), ev.color(p, "color2"));
            let mode = ev.str(p, "paint");
            let (mut cv, _) = canvas(lb, cx);
            let (lx, ly) = (lb.x as f64, lb.y as f64);
            let (fw, fh) = (cx.out_w as f64, cx.out_h as f64);
            let k = 3.0 / zoom / fh.max(1.0);
            let w = cv.width() as usize;
            cv.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w {
                    let (px, py) = ((xx as f64 + lx + 0.5 - fw / 2.0) * k + center.0, (yy as f64 + ly + 0.5 - fh / 2.0) * k + center.1);
                    let (mut zr, mut zi, cr, ci) = if set == "julia" { (px, py, jc.0, jc.1) } else { (0.0, 0.0, px, py) };
                    let mut n = 0;
                    while n < iters && zr * zr + zi * zi < 256.0 {
                        if set == "burningship" {
                            zr = zr.abs();
                            zi = zi.abs();
                        }
                        let t2 = zr * zr - zi * zi + cr;
                        zi = 2.0 * zr * zi + ci;
                        zr = t2;
                        n += 1;
                    }
                    let o = &mut row[xx * 4..xx * 4 + 4];
                    if n >= iters {
                        put(o, c1.r * 0.2, c1.g * 0.2, c1.b * 0.2, 1.0);
                        continue;
                    }
                    let sm = n as f64 + 1.0 - ((zr * zr + zi * zi).ln() / 2.0).ln().max(1e-9) / std::f64::consts::LN_2;
                    let v = ((sm as f32 / 32.0 * cyc + off).rem_euclid(1.0) * 2.0 - 1.0).abs();
                    put(o, c1.r + (c2.r - c1.r) * v, c1.g + (c2.g - c1.g) * v, c1.b + (c2.b - c1.b) * v, 1.0);
                }
            });
            finish(lb, cv, &mode);
        }
        "paintbucket" => {
            let c = pt("point");
            let tol = ev.f(p, "tolerance") / 100.0;
            let col = ev.color(p, "color");
            let by = ev.str(p, "by");
            let mode = ev.str(p, "paint");
            let pm = lb.pm.get();
            let (w, h) = (pm.width() as usize, pm.height() as usize);
            let (sx, sy) = (c.0 as i32 - lb.x, c.1 as i32 - lb.y);
            if sx < 0 || sy < 0 || sx as usize >= w || sy as usize >= h {
                return true;
            }
            let d = pm.data();
            let get = |i: usize| straight(&d[i * 4..i * 4 + 4]);
            let seed = get(sy as usize * w + sx as usize);
            let close = |q: [f32; 4]| match by.as_str() {
                "luma" => (luma(q[0], q[1], q[2]) * q[3] - luma(seed[0], seed[1], seed[2]) * seed[3]).abs() <= tol,
                "alpha" => (q[3] - seed[3]).abs() <= tol,
                _ => ((q[0] * q[3] - seed[0] * seed[3]).powi(2) + (q[1] * q[3] - seed[1] * seed[3]).powi(2) + (q[2] * q[3] - seed[2] * seed[3]).powi(2) + (q[3] - seed[3]).powi(2)).sqrt() / 2.0 <= tol,
            };
            let mut m = vec![0u8; w * h];
            let mut stack = vec![sy as usize * w + sx as usize];
            while let Some(i) = stack.pop() {
                if m[i] != 0 || !close(get(i)) {
                    continue;
                }
                m[i] = 255;
                let (x, y) = (i % w, i / w);
                if x > 0 { stack.push(i - 1); }
                if x + 1 < w { stack.push(i + 1); }
                if y > 0 { stack.push(i - w); }
                if y + 1 < h { stack.push(i + w); }
            }
            blur_mask(&mut m, w, h, ev.f(p, "feather") * s / 2.0);
            let mut cv = new_pixmap(w as u32, h as u32);
            cv.data_mut().par_chunks_mut(4).enumerate().for_each(|(i, o)| {
                let a = m[i] as f32 / 255.0;
                if a > 0.0 {
                    put(o, col.r, col.g, col.b, a * col.a);
                }
            });
            finish(lb, cv, &mode);
        }
        "scribble" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let (sn, cs) = ev.f(p, "angle").to_radians().sin_cos();
            let wd = (ev.f(p, "width") * s).max(0.5);
            let sp = (ev.f(p, "spacing") * s).max(1.0);
            let wig = ev.f(p, "wiggle") * s;
            let speed = ev.f(p, "speed");
            let (st, en) = (ev.f(p, "start") / 100.0, ev.f(p, "end") / 100.0);
            let col = ev.color(p, "color");
            let mode = ev.str(p, "paint");
            let phase = if speed > 0.0 { (t * speed).floor() as u64 } else { 0 };
            // the layer's shape, sampled along rotated lines
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data().to_vec();
            let inside = |x: f32, y: f32| sample(&sd, w, h, x - lb.x as f32, y - lb.y as f32)[3] > 127.0;
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            let half = (bw * bw + bh * bh).sqrt() / 2.0;
            let nl = ((2.0 * half / sp).ceil() as i32).max(1);
            let mut runs: Vec<Vec<(f32, f32)>> = vec![];
            for k in 0..nl {
                let v = -half + (k as f32 + 0.5) * sp;
                let mut cur: Option<(f32, f32)> = None;
                let step = (wd * 0.75).max(1.0);
                let mut u = -half;
                while u <= half + step {
                    let (x, y) = (ccx + u * cs - v * sn, ccy + u * sn + v * cs);
                    let ins = u <= half && inside(x, y);
                    match (ins, cur) {
                        (true, None) => cur = Some((x, y)),
                        (false, Some(a)) => {
                            let j = |q: u32| (rnd(k as u32 * 7 + q, runs.len() as u32, phase) - 0.5) * 2.0 * wig;
                            runs.push(vec![(a.0 + j(1), a.1 + j(2)), (x - step * cs + j(3), y - step * sn + j(4))]);
                            cur = None;
                        }
                        _ => {}
                    }
                    u += step;
                }
            }
            let total = runs.len().max(1) as f32;
            let (i0, i1) = ((st * total).floor() as usize, (en * total).ceil() as usize);
            let (mut cv, ct) = canvas(lb, cx);
            let mut pb = PathBuilder::new();
            let mut last: Option<(f32, f32)> = None;
            for (i, r) in runs.iter().enumerate().take(i1.min(runs.len())).skip(i0) {
                let (a, b) = if i % 2 == 0 { (r[0], r[1]) } else { (r[1], r[0]) };
                let frac = ((en * total - i as f32).clamp(0.0, 1.0)).max(if i + 1 < i1 { 1.0 } else { 0.0 });
                let b = (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac);
                match last {
                    Some(l) if ((l.0 - a.0).powi(2) + (l.1 - a.1).powi(2)).sqrt() < sp * 3.0 => pb.line_to(a.0, a.1),
                    _ => pb.move_to(a.0, a.1),
                }
                pb.line_to(b.0, b.1);
                last = Some(b);
            }
            if let Some(path) = pb.finish() {
                cv.stroke_path(&path, &paint_of(col, 1.0), &Stroke { width: wd, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, ct, None);
            }
            finish(lb, cv, &mode);
        }
        "brushwriteon" => {
            let size = (ev.f(p, "size") * s).max(0.5);
            let col = ev.color(p, "color");
            let life = ev.num(p, "life");
            let mode = ev.str(p, "paint");
            let t1 = ev.t.max(0.0);
            let t0 = if life > 0.0 { (t1 - life).max(0.0) } else { 0.0 };
            let n = (((t1 - t0) * 60.0).ceil() as usize).clamp(1, 6000);
            let mut pb = PathBuilder::new();
            for i in 0..=n {
                let tt = t0 + (t1 - t0) * i as f64 / n as f64;
                let v = ev.with_t(tt).vec(p, "brush");
                let (x, y) = (v.0 as f32 * s, v.1 as f32 * s);
                if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            let (mut cv, ct) = canvas(lb, cx);
            if let Some(path) = pb.finish() {
                cv.stroke_path(&path, &paint_of(col, 1.0), &Stroke { width: size, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, ct, None);
            }
            let soft = (1.0 - ev.f(p, "hardness")).clamp(0.0, 1.0) * size / 3.0;
            if soft > 0.3 {
                blur_pixmap(&mut cv, soft, 0);
            }
            finish(lb, cv, &mode);
        }
        // ---------------------------------------------------------- simulations
        "shatter" | "pixelpolly" => {
            let tt = if name == "shatter" {
                let tp = ev.f(p, "time");
                if tp >= 0.0 { tp } else { t - ev.f(p, "at") }
            } else {
                t - ev.f(p, "at")
            };
            if tt <= 0.0 {
                return true;
            }
            let (bx, by, bw, bh) = layer_box(lb);
            let (pattern, size) = if name == "shatter" { (ev.str(p, "pattern"), ev.f(p, "size") * s) } else { (ev.str(p, "shape"), ev.f(p, "grid") * s) };
            let polys = pieces(&pattern, bx, by, bw, bh, size.max(4.0), 17);
            let fc = pt("center");
            let (radius, strength) = if name == "shatter" { (ev.f(p, "radius") * s, ev.f(p, "strength") * s) } else { (f32::MAX, ev.f(p, "force") * s) };
            let grav = ev.f(p, "gravity") * s;
            let spin = ev.f(p, "spin").to_radians();
            let randomness = if name == "shatter" { 0.4 } else { ev.f(p, "random") };
            let depth = if name == "shatter" { ev.f(p, "depth") } else { 0.4 };
            let src = LayerBuf { pm: Pm::Owned(lb.pm.get().clone()), x: lb.x, y: lb.y };
            let (mut cv, ct) = canvas(lb, cx);
            draw_pieces(&src, &mut cv, ct, &polys, depth, |k, c| {
                let (dx, dy) = (c.0 - fc.0, c.1 - fc.1);
                let d = (dx * dx + dy * dy).sqrt().max(1e-3);
                if d > radius {
                    return Some((0.0, 0.0, 0.0, 1.0));
                }
                let falloff = if radius == f32::MAX { 1.0 } else { 1.0 - d / radius };
                let r1 = rnd(k as u32, 1, 5) - 0.5;
                let r2 = rnd(k as u32, 2, 5) - 0.5;
                let sp = strength * falloff * (1.0 + r1 * randomness);
                let ang = dy.atan2(dx) + r2 * randomness * 1.2;
                let (vx, vy) = (ang.cos() * sp, ang.sin() * sp);
                let rot = spin * tt * (rnd(k as u32, 3, 5) * 2.0 - 1.0);
                let tumble = (spin * tt * (0.5 + rnd(k as u32, 4, 5))).cos().abs();
                Some((vx * tt, vy * tt + 0.5 * grav * tt * tt, rot, tumble))
            });
            lb.pm = Pm::Owned(cv);
        }
        "carddance" => {
            let rows = (ev.num(p, "rows").round() as usize).clamp(1, 60);
            let cols = (ev.num(p, "cols").round() as usize).clamp(1, 60);
            let (bx, by, bw, bh) = layer_box(lb);
            let map = super::effects::layer_param(cx, ev, p, "map");
            let src = lb.pm.get().clone();
            let (sw, sh) = (src.width() as i32, src.height() as i32);
            let (lx0, ly0) = (lb.x, lb.y);
            let (xm, ym, zm) = (ev.f(p, "x") * s, ev.f(p, "y") * s, ev.f(p, "z") * s);
            let (rx, ry, rz) = (ev.f(p, "rotX").to_radians(), ev.f(p, "rotY").to_radians(), ev.f(p, "rotZ").to_radians());
            let scl = ev.f(p, "scale");
            let gap = ev.f(p, "gap");
            let shading = ev.f(p, "shading");
            let f = bw.max(bh) * 2.0;
            let (fcx, fcy) = (bx + bw / 2.0, by + bh / 2.0);
            let (cw, chh) = (bw / cols as f32, bh / rows as f32);
            let mut cards = vec![];
            for j in 0..rows {
                for i in 0..cols {
                    let (ccx, ccy) = (bx + (i as f32 + 0.5) * cw, by + (j as f32 + 0.5) * chh);
                    let g = match &map {
                        Some(m) => {
                            let (lx, ly) = (ccx as i32 - m.x, ccy as i32 - m.y);
                            if lx < 0 || ly < 0 || lx >= m.w() as i32 || ly >= m.h() as i32 { 0.0 } else { let c = straight(&m.pm.get().data()[((ly * m.w() as i32 + lx) * 4) as usize..][..4]); luma(c[0], c[1], c[2]) }
                        }
                        None => {
                            let sp = sample(src.data(), sw, sh, ccx - lx0 as f32, ccy - ly0 as f32);
                            if sp[3] > 0.0 { luma(sp[0], sp[1], sp[2]) / sp[3] } else { 0.0 }
                        }
                    };
                    let k = 1.0 + scl * g;
                    let hw = cw * (1.0 - gap) / 2.0 * k;
                    let hh = chh * (1.0 - gap) / 2.0 * k;
                    let (a, b, c) = (rx * g, ry * g, rz * g);
                    let rotp = |x: f32, y: f32| {
                        let (x, y) = (x * c.cos() - y * c.sin(), x * c.sin() + y * c.cos());
                        let (x, z) = (x * b.cos(), -x * b.sin());
                        let (y, z) = (y * a.cos() - z * a.sin(), y * a.sin() + z * a.cos());
                        (x, y, z)
                    };
                    let center = (ccx + xm * g - fcx, ccy + ym * g - fcy, zm * g);
                    let corners = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| {
                        let (x, y, z) = rotp(x, y);
                        let (x, y, z) = (x + center.0, y + center.1, z + center.2);
                        let pz = f / (f + z).max(f * 0.05);
                        ((fcx + x * pz) as f64, (fcy + y * pz) as f64)
                    });
                    let nz = (a.cos() * b.cos()).abs();
                    cards.push((center.2, i, j, corners, nz));
                }
            }
            cards.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let (mut cv, _) = canvas(lb, cx);
            let (cvx, cvy) = (lb.x, lb.y);
            let clip = super::pixel::IRect { x: cvx, y: cvy, w: cv.width() as i32, h: cv.height() as i32 };
            for (_, i, j, q, nz) in cards {
                let (x0, y0) = ((bx + i as f32 * cw) as i32 - lx0, (by + j as f32 * chh) as i32 - ly0);
                let (cw_, ch_) = ((cw.ceil() as i32).max(1), (chh.ceil() as i32).max(1));
                let mut piece = new_pixmap(cw_ as u32, ch_ as u32);
                super::pixel::blit(&mut piece, &src, -x0, -y0);
                if shading > 0.0 && nz < 0.999 {
                    let k = 1.0 - (1.0 - nz) * shading;
                    for v in piece.data_mut().chunks_exact_mut(4) {
                        for c in &mut v[..3] {
                            *c = (*c as f32 * k) as u8;
                        }
                    }
                }
                if let Some(w) = super::warp::warp_to_quad(&piece, q, clip) {
                    src_over(&mut cv, w.pm.get(), w.x - cvx, w.y - cvy, 1.0);
                }
            }
            lb.pm = Pm::Owned(cv);
        }
        "caustics" => {
            let map = super::effects::layer_param(cx, ev, p, "map");
            let scl = (ev.f(p, "scale") * s).max(1.0);
            let hgt = ev.f(p, "height");
            let z = t * ev.f(p, "speed");
            let refr = ev.f(p, "refraction") * s;
            let caus = ev.f(p, "caustics");
            let col = ev.color(p, "color");
            let tint = ev.f(p, "tint");
            let hf = |x: f32, y: f32| -> f32 {
                match &map {
                    Some(m) => {
                        let (lx, ly) = (x as i32 - m.x, y as i32 - m.y);
                        if lx < 0 || ly < 0 || lx >= m.w() as i32 || ly >= m.h() as i32 { 0.5 } else { let c = straight(&m.pm.get().data()[((ly * m.w() as i32 + lx) * 4) as usize..][..4]); luma(c[0], c[1], c[2]) }
                    }
                    None => fbm(x / scl, y / scl, z, 3.0, Kind::Smooth, 13),
                }
            };
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data().to_vec();
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let e = scl * 0.08;
            lb.pm.make_mut().data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w as usize {
                    let o = &mut row[xx * 4..xx * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let (x, y) = (xx as f32 + ox + 0.5, yy as f32 + oy + 0.5);
                    let h0 = hf(x, y);
                    let (gx, gy) = ((hf(x + e, y) - hf(x - e, y)) * hgt, (hf(x, y + e) - hf(x, y - e)) * hgt);
                    let lap = (hf(x + e, y) + hf(x - e, y) + hf(x, y + e) + hf(x, y - e) - 4.0 * h0) * hgt;
                    let sp = sample(&sd, w, h, xx as f32 + 0.5 + gx * refr * 8.0, yy as f32 + 0.5 + gy * refr * 8.0);
                    let c = if sp[3] > 0.0 { [sp[0] / sp[3], sp[1] / sp[3], sp[2] / sp[3]] } else { let q = straight(o); [q[0], q[1], q[2]] };
                    let light = 1.0 + (-lap).max(0.0) * caus * 40.0;
                    let a = o[3] as f32 / 255.0;
                    let mix = |q: usize, cc: f32| (c[q] * light) * (1.0 - tint) + cc * tint;
                    put(o, mix(0, col.r), mix(1, col.g), mix(2, col.b), a);
                }
            });
        }
        "waveworld" => {
            let p1 = pt("producer");
            let p2r = ev.vec(p, "producer2");
            let p2 = if p2r.0 < 0.0 && p2r.1 < 0.0 { None } else { Some((p2r.0 as f32 * s, p2r.1 as f32 * s)) };
            let freq = ev.f(p, "frequency");
            let speed = (ev.f(p, "speed") * s).max(1.0);
            let damp = ev.f(p, "damping") / s.max(1e-3);
            let amp = ev.f(p, "amplitude");
            let view = ev.str(p, "view");
            let col = ev.color(p, "color");
            let lam = speed / freq.max(0.01);
            let height = move |x: f32, y: f32| -> f32 {
                let mut hsum = 0.0;
                for pr in std::iter::once(p1).chain(p2) {
                    let d = ((x - pr.0).powi(2) + (y - pr.1).powi(2)).sqrt();
                    if d > speed * t {
                        continue;
                    }
                    hsum += (2.0 * PI * (freq * t - d / lam)).sin() * (-damp * d).exp() * (1.0 - smoothstep(speed * t * 0.9, speed * t, d));
                }
                hsum * amp
            };
            let (mut cv, _) = canvas(lb, cx);
            let (lx, ly) = (lb.x as f32, lb.y as f32);
            let w = cv.width() as usize;
            cv.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w {
                    let (x, y) = (xx as f32 + lx + 0.5, yy as f32 + ly + 0.5);
                    let hv = height(x, y);
                    let o = &mut row[xx * 4..xx * 4 + 4];
                    if view == "shaded" {
                        let (gx, gy) = (height(x + 1.0, y) - hv, height(x, y + 1.0) - hv);
                        let l = (0.75 - (gx + gy) * lam * 0.08).clamp(0.2, 1.6);
                        let spec = (-(gx + gy) * lam * 0.1).max(0.0).powi(6);
                        put(o, col.r * l + spec, col.g * l + spec, col.b * l + spec, 1.0);
                    } else {
                        let v = (0.5 + hv * 0.5).clamp(0.0, 1.0);
                        put(o, v, v, v, 1.0);
                    }
                }
            });
            lb.pm = Pm::Owned(cv);
        }
        "ballaction" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let sp = (ev.f(p, "spacing") * s).max(2.0);
            let size = ev.f(p, "size") * sp / 2.0;
            let scat = ev.f(p, "scatter") * s;
            let twist = ev.f(p, "twist").to_radians();
            let rot = ev.f(p, "rotation").to_radians();
            let inst = ev.f(p, "instability");
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            let phase = (t * 8.0).floor() as u64;
            let mut balls = vec![];
            let (nx, ny) = ((bw / sp) as i32 + 1, (bh / sp) as i32 + 1);
            for j in 0..ny {
                for i in 0..nx {
                    let (x, y) = (bx + (i as f32 + 0.5) * sp, by + (j as f32 + 0.5) * sp);
                    let c = sample(src.data(), w, h, x - ox, y - oy);
                    if c[3] < 25.0 {
                        continue;
                    }
                    let (dx, dy) = (x - ccx, y - ccy);
                    let tw = twist * dy / bh.max(1.0);
                    let (x3, z3) = (dx * (rot + tw).cos(), dx * (rot + tw).sin());
                    let jit = inst * sp * 0.5;
                    let r = |q: u32| rnd(i as u32 * 3 + q, j as u32, if inst > 0.0 { phase } else { 0 }) - 0.5;
                    let (px, py, pz) = (x3 + r(0) * (scat * 2.0 + jit), dy + r(1) * (scat * 2.0 + jit), z3 + r(2) * scat * 2.0);
                    let f = bw.max(bh) * 2.0;
                    let k = f / (f + pz).max(f * 0.05);
                    balls.push((pz, ccx + px * k, ccy + py * k, size * k, [c[0] / c[3], c[1] / c[3], c[2] / c[3]]));
                }
            }
            balls.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let (mut cv, ct) = canvas(lb, cx);
            for (_, x, y, r, c) in balls {
                let Some(path) = PathBuilder::from_circle(x, y, r.max(0.3)) else { continue };
                let base = Color { r: c[0], g: c[1], b: c[2], a: 1.0 };
                let dark = Color { r: c[0] * 0.35, g: c[1] * 0.35, b: c[2] * 0.35, a: 1.0 };
                let light = Color { r: (c[0] + 1.0) / 2.0, g: (c[1] + 1.0) / 2.0, b: (c[2] + 1.0) / 2.0, a: 1.0 };
                let mut paint = paint_of(base, 1.0);
                if let Some(sh) = RadialGradient::new(Point::from_xy(x - r * 0.35, y - r * 0.35), 0.0, Point::from_xy(x, y), r * 1.05, vec![GradientStop::new(0.0, sc(light, 1.0)), GradientStop::new(0.45, sc(base, 1.0)), GradientStop::new(1.0, sc(dark, 1.0))], SpreadMode::Pad, Transform::identity()) {
                    paint.shader = sh;
                }
                cv.fill_path(&path, &paint, FillRule::Winding, ct, None);
            }
            lb.pm = Pm::Owned(cv);
        }
        "scatterize" => {
            let amt = ev.f(p, "amount") * s;
            if amt < 0.3 {
                return true;
            }
            let (sn, cs) = ev.f(p, "direction").to_radians().sin_cos();
            let twist = ev.f(p, "twist").to_radians();
            let sweep = ev.f(p, "sweep");
            let g = (ev.f(p, "grain") * s).round().max(1.0) as i32;
            let (bx, by, bw, bh) = layer_box(lb);
            let src = lb.pm.get().clone();
            let (sw, sh) = (src.width() as i32, src.height() as i32);
            let (ox, oy) = (lb.x, lb.y);
            let (mut cv, _) = canvas(lb, cx);
            let (cvx, cvy) = (lb.x, lb.y);
            let (cw, chh) = (cv.width() as i32, cv.height() as i32);
            let sd = src.data();
            let (ccx, ccy) = (bx + bw / 2.0, by + bh / 2.0);
            let diag = (bw * bw + bh * bh).sqrt().max(1.0);
            let out = cv.data_mut();
            for gy in (0..sh).step_by(g as usize) {
                for gx in (0..sw).step_by(g as usize) {
                    let i = ((gy * sw + gx) * 4) as usize;
                    if sd[i + 3] == 0 {
                        continue;
                    }
                    let (x, y) = ((gx + ox) as f32, (gy + oy) as f32);
                    let along = ((x - ccx) * cs + (y - ccy) * sn) / diag + 0.5;
                    // with a sweep the leading side (along the drift) goes first
                    let k = if sweep > 0.0 { (amt / diag * 2.0 * (1.0 + sweep) - (1.0 - along) * sweep * 2.0).clamp(0.0, 1.0) } else { 1.0 };
                    let r1 = rnd(gx as u32, gy as u32, 21);
                    let r2 = rnd(gy as u32, gx as u32, 22) - 0.5;
                    let d = amt * k * (0.3 + r1);
                    let ang = r2 * 1.4 + twist * k * r1;
                    let (dx, dy) = (cs * ang.cos() - sn * ang.sin(), sn * ang.cos() + cs * ang.sin());
                    let (tx, ty) = (x + dx * d, y + dy * d);
                    let fade = (1.0 - k * r1 * 0.8).clamp(0.0, 1.0);
                    for yy in 0..g {
                        for xx in 0..g {
                            let (sx, sy) = (gx + xx, gy + yy);
                            if sx >= sw || sy >= sh {
                                continue;
                            }
                            let si = ((sy * sw + sx) * 4) as usize;
                            let (dxp, dyp) = (tx as i32 + xx - cvx, ty as i32 + yy - cvy);
                            if dxp < 0 || dyp < 0 || dxp >= cw || dyp >= chh {
                                continue;
                            }
                            let di = ((dyp * cw + dxp) * 4) as usize;
                            let a = sd[si + 3] as f32 * fade / 255.0;
                            for q in 0..4 {
                                out[di + q] = (sd[si + q] as f32 * fade + out[di + q] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                }
            }
            super::pixel::fix_premul(cv.data_mut());
            lb.pm = Pm::Owned(cv);
        }
        "drizzle" => {
            let rate = ev.f(p, "rate");
            let life = ev.f(p, "life").max(0.05);
            let speed = ev.f(p, "speed") * s;
            let hgt = ev.f(p, "height") * s;
            let light = ev.f(p, "light");
            if rate <= 0.0 || hgt <= 0.0 {
                return true;
            }
            let (bx, by, bw, bh) = layer_box(lb);
            let first = ((t - life) * rate).floor().max(0.0) as i64;
            let last = (t * rate).floor() as i64;
            let drops: Vec<(f32, f32, f32)> = (first..=last)
                .filter_map(|k| {
                    let t0 = k as f32 / rate;
                    let age = t - t0;
                    (age >= 0.0 && age < life).then(|| (bx + rnd(k as u32, 1, 8) * bw, by + rnd(k as u32, 2, 8) * bh, age))
                })
                .collect();
            if drops.is_empty() {
                return true;
            }
            let wl = (speed * 0.12).max(2.0);
            let field = |x: f32, y: f32| -> f32 {
                drops.iter().map(|(dx, dy, age)| {
                    let d = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt();
                    let r = age * speed;
                    let u = (d - r) / wl;
                    (1.0 - age / life) * (-u * u).exp() * (u * PI * 1.5).sin()
                }).sum()
            };
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let sd = src.data().to_vec();
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            lb.pm.make_mut().data_mut().par_chunks_mut(w as usize * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w as usize {
                    let o = &mut row[xx * 4..xx * 4 + 4];
                    if o[3] == 0 {
                        continue;
                    }
                    let (x, y) = (xx as f32 + ox + 0.5, yy as f32 + oy + 0.5);
                    let (gx, gy) = (field(x + 1.0, y) - field(x - 1.0, y), field(x, y + 1.0) - field(x, y - 1.0));
                    if gx.abs() + gy.abs() < 1e-4 {
                        continue;
                    }
                    let sp = sample(&sd, w, h, xx as f32 + 0.5 + gx * hgt, yy as f32 + 0.5 + gy * hgt);
                    let l = 1.0 - (gx + gy) * light * 0.6;
                    let c = if sp[3] > 0.0 { [sp[0] / sp[3], sp[1] / sp[3], sp[2] / sp[3]] } else { let q = straight(o); [q[0], q[1], q[2]] };
                    let a = o[3] as f32 / 255.0;
                    put(o, c[0] * l, c[1] * l, c[2] * l, a);
                }
            });
        }
        "hair" => {
            let (bx, by, bw, bh) = layer_box(lb);
            let len = ev.f(p, "length") * s;
            let th = (ev.f(p, "thickness") * s).max(0.3);
            let dens = ev.f(p, "density").max(0.01);
            let weight = ev.f(p, "weight");
            let wind = ev.f(p, "wind");
            let ang = ev.f(p, "angle").to_radians();
            let mode = ev.str(p, "paint");
            let sp = (6.0 * s / dens.sqrt()).max(1.5);
            let src = lb.pm.get().clone();
            let (w, h) = (src.width() as i32, src.height() as i32);
            let (ox, oy) = (lb.x as f32, lb.y as f32);
            let (nx, ny) = ((bw / sp) as i32 + 1, (bh / sp) as i32 + 1);
            let mut strands = vec![];
            for j in 0..ny {
                for i in 0..nx {
                    let (x, y) = (bx + (i as f32 + rnd(i as u32, j as u32, 41)) * sp, by + (j as f32 + rnd(j as u32, i as u32, 42)) * sp);
                    let c = sample(src.data(), w, h, x - ox, y - oy);
                    if c[3] < 128.0 {
                        continue;
                    }
                    strands.push((x, y, [c[0] / c[3], c[1] / c[3], c[2] / c[3]], rnd(i as u32, j as u32, 43)));
                }
                if strands.len() > 60000 {
                    break;
                }
            }
            let (mut cv, ct) = canvas(lb, cx);
            for (x, y, c, r) in strands {
                let sway = wind * ((t * 1.7 + x * 0.01 + r * 6.0).sin() * 0.6 + fbm(x * 0.004, y * 0.004, t * 0.5, 2.0, Kind::Smooth, 9) - 0.5);
                let a = ang + sway * 0.6 + (r - 0.5) * 0.3;
                let l = len * (0.7 + r * 0.6);
                let (dx, dy) = (a.cos() * l, a.sin() * l);
                let mut pb = PathBuilder::new();
                pb.move_to(x, y);
                pb.quad_to(x + dx * 0.5, y + dy * 0.5, x + dx + sway * l * 0.3, y + dy + weight * l);
                let Some(path) = pb.finish() else { continue };
                let k = 0.8 + r * 0.4;
                cv.stroke_path(&path, &paint_of(Color { r: c[0] * k, g: c[1] * k, b: c[2] * k, a: 1.0 }, 1.0), &Stroke { width: th, line_cap: LineCap::Round, ..Default::default() }, ct, None);
            }
            finish(lb, cv, &mode);
        }
        "mercury" => {
            let pr = pt("producer");
            let rad = ev.f(p, "radius") * s;
            let rate = ev.f(p, "rate");
            let life = ev.f(p, "life").max(0.1);
            let vel = ev.f(p, "velocity") * s;
            let grav = ev.f(p, "gravity") * s;
            let size = (ev.f(p, "size") * s).max(1.0);
            let light = ev.f(p, "light");
            let mode = ev.str(p, "paint");
            if rate <= 0.0 {
                return true;
            }
            let first = ((t - life) * rate).floor().max(0.0) as i64;
            let last = (t * rate).floor() as i64;
            let blobs: Vec<(f32, f32, f32)> = (first..=last)
                .filter_map(|k| {
                    let age = t - k as f32 / rate;
                    if !(0.0..life).contains(&age) {
                        return None;
                    }
                    let a = rnd(k as u32, 1, 61) * 2.0 * PI;
                    let r0 = rnd(k as u32, 2, 61).sqrt() * rad;
                    let d = -PI / 2.0 + (rnd(k as u32, 3, 61) - 0.5) * 1.6;
                    let v = vel * (0.6 + rnd(k as u32, 4, 61) * 0.8);
                    let (x, y) = (pr.0 + a.cos() * r0 + d.cos() * v * age, pr.1 + a.sin() * r0 + d.sin() * v * age + 0.5 * grav * age * age);
                    Some((x, y, size * (1.0 - age / life * 0.6)))
                })
                .collect();
            let src = lb.pm.get().clone();
            let (sw, sh) = (src.width() as i32, src.height() as i32);
            let tint = {
                let c = sample(src.data(), sw, sh, pr.0 - lb.x as f32, pr.1 - lb.y as f32);
                if c[3] > 0.0 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [0.8, 0.82, 0.85] }
            };
            let (mut cv, _) = canvas(lb, cx);
            let (lx, ly) = (lb.x as f32, lb.y as f32);
            let w = cv.width() as usize;
            let field = |x: f32, y: f32| blobs.iter().map(|(bx2, by2, r)| r * r / ((x - bx2).powi(2) + (y - by2).powi(2) + 1.0)).sum::<f32>();
            cv.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(yy, row)| {
                for xx in 0..w {
                    let (x, y) = (xx as f32 + lx + 0.5, yy as f32 + ly + 0.5);
                    let f = field(x, y);
                    if f < 0.8 {
                        continue;
                    }
                    let a = smoothstep(0.8, 1.0, f);
                    let (gx, gy) = (field(x + 1.0, y) - field(x - 1.0, y), field(x, y + 1.0) - field(x, y - 1.0));
                    let gl = (gx * gx + gy * gy).sqrt().max(1e-5);
                    let (nx, ny) = (gx / gl, gy / gl);
                    let edge = (1.0 / f).clamp(0.0, 1.0);
                    let nd = (-(nx * -0.6 + ny * -0.8)).max(0.0) * edge;
                    let l = 0.45 + 0.4 * (1.0 - edge) + nd * 0.5 * light;
                    let spec = (nd.powi(10)) * light;
                    put(&mut row[xx * 4..xx * 4 + 4], tint[0] * l + spec, tint[1] * l + spec, tint[2] * l + spec, a);
                }
            });
            finish(lb, cv, &mode);
        }
        _ => return false,
    }
    true
}
