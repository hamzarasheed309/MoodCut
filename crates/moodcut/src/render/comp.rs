//! The MoodCut compositor: evaluates a comp at time t and renders it to a
//! premultiplied RGBA pixmap. Layers are rendered in parallel (rayon) into
//! bbox-sized buffers in output space, then composited bottom-to-top.

use super::decode::{FrameRef, FrameServer, ReaderSpec};
use super::effects::{self, FxCtx};
use super::eval::{hash_str, Ev};
use super::masks::{self, LBounds};
use super::matte;
use super::grade;
use super::light3d::{self, Plane};
use super::pixel::{self, blur_pixmap, lerp_into, src_over, IRect, LayerBuf, Pm};
use super::shapes;
use super::text::{self, TextStyle};
use super::warp::{self, Cam};
use crate::model::anim::{Curve, Ease};
use crate::model::expr::ExprCtx;
use crate::model::project::*;
use crate::model::schema::{self, VCtx};
use crate::model::value::{Color, Val};
use anyhow::{anyhow, Result};
use rayon::prelude::*;
use resvg::tiny_skia::{BlendMode, FillRule, FilterQuality, Paint, Pixmap, PixmapPaint, Point, Rect, Stroke, Transform};
use std::collections::HashSet;

pub struct RenderCtx<'a> {
    pub p: &'a Project,
    pub frames: &'a FrameServer,
    /// Faster, lower-quality sampling (previews).
    pub draft: bool,
    /// Captures one layer's mask matte while rendering (`preview view=matte`).
    pub probe: Option<&'a MatteProbe>,
}

/// A request to capture the matte of a mask expression on one layer, exactly
/// as the compositor rasterizes it, plus the mask outlines and path vertices.
pub struct MatteProbe {
    pub item: String,
    pub expr: String,
    pub out: parking_lot::Mutex<Option<ProbeOut>>,
}

/// A captured matte in output pixels.
pub struct ProbeOut {
    /// Buffer rect in output px.
    pub rect: IRect,
    pub alpha: Vec<u8>,
    /// Mask outlines in output px.
    pub outlines: Vec<resvg::tiny_skia::Path>,
    /// Path-mask vertices in output px, per mask (numbered from 1).
    pub verts: Vec<(String, Vec<(f32, f32)>)>,
}

impl MatteProbe {
    pub fn new(item: &str, expr: &str) -> MatteProbe {
        MatteProbe { item: item.to_string(), expr: expr.to_string(), out: parking_lot::Mutex::new(None) }
    }
}

/// Fills a probe for `it` from its layer buffer (before masks cut and effects run).
fn capture_probe(pr: &MatteProbe, it: &Item, lb: &LayerBuf, ev: &Ev, b: LBounds, m: Transform, scale: f32) {
    let Ok(Some(e)) = matte::parse(&pr.expr) else { return };
    let Some(mt) = matte::eval(&e, lb, &it.masks, ev, b, m, scale) else { return };
    let mev = ev.with_lists(&[schema::MASK]);
    let mut outlines = vec![];
    let mut verts = vec![];
    for id in e.ids() {
        let Some(mk) = it.masks.iter().find(|x| x.id.eq_ignore_ascii_case(id)) else { continue };
        if let Some(path) = masks::mask_path(mk, &mev, b).and_then(|p| p.transform(m)) {
            outlines.push(path);
        }
        let v: Vec<(f32, f32)> = masks::path_vertices_px(mk, &mev, b)
            .into_iter()
            .map(|(x, y)| {
                let mut pt = Point::from_xy(x, y);
                m.map_point(&mut pt);
                (pt.x, pt.y)
            })
            .collect();
        if !v.is_empty() {
            verts.push((mk.id.clone(), v));
        }
    }
    *pr.out.lock() = Some(ProbeOut { rect: lb.rect(), alpha: mt.alpha.clone(), outlines, verts });
}

/// A clip whose file is missing, in previews: Premiere's offline red, with darker
/// diagonal stripes so it can't pass for a red shot.
fn offline_frame(w: u32, h: u32) -> FrameRef {
    let (w, h) = (w.max(2), h.max(2));
    let Some(mut pm) = Pixmap::new(w, h) else { return std::sync::Arc::new(Pixmap::new(2, 2).unwrap()) };
    let stripe = (w.max(h) / 12).max(4);
    for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let c: [u8; 4] = if (x + y) / stripe % 2 == 0 { [120, 18, 26, 255] } else { [170, 30, 40, 255] };
        px.copy_from_slice(&c);
    }
    std::sync::Arc::new(pm)
}

/// Output size for a comp at a preview scale (even dimensions for encoders).
pub fn out_size(comp: &Comp, scale: f32) -> (u32, u32) {
    let w = ((comp.w as f32 * scale).round() as u32 / 2 * 2).max(2);
    let h = ((comp.h as f32 * scale).round() as u32 / 2 * 2).max(2);
    (w, h)
}

/// Renders a comp frame at time `t` (seconds) and scale.
pub fn render_frame(rc: &RenderCtx, comp_id: &str, t: f64, scale: f32) -> Result<Pixmap> {
    let comp = rc.p.comp(comp_id).ok_or_else(|| anyhow!("no comp {comp_id}"))?;
    let (w, h) = out_size(comp, scale);
    let mut out = Pixmap::new(w, h).ok_or_else(|| anyhow!("bad output size"))?;
    let (sx, sy) = (w as f32 / comp.w as f32, h as f32 / comp.h as f32);
    let cr = CompR { rc, comp, sx, sy, ow: w as i32, oh: h as i32, path: String::new(), depth: 0, scene: Default::default(), base: Transform::from_scale(sx, sy) };
    cr.render(t, &mut out)?;
    Ok(out)
}

/// The layer's effects switch (After Effects' fx): off turns all its effects off.
fn fx_enabled(it: &Item) -> bool {
    it.props.get("effects").is_none_or(|a| a.v.bool())
}

/// True for an effect marked as a parallel node.
fn is_parallel(e: &Effect) -> bool {
    e.props.get("parallel").is_some_and(|a| a.v.bool())
}

/// Parallel mixer: adds `after - input` to `dst` (all the same size), so
/// each parallel node's change counts once.
fn add_delta(dst: &mut Pixmap, after: &Pixmap, input: &Pixmap) {
    dst.data_mut().par_chunks_mut(4).zip(after.data().par_chunks(4)).zip(input.data().par_chunks(4)).for_each(|((d, a), i)| {
        for c in 0..4 {
            d[c] = (d[c] as i32 + a[c] as i32 - i[c] as i32).clamp(0, 255) as u8;
        }
        for c in 0..3 {
            d[c] = d[c].min(d[3]);
        }
    });
}

/// How a node joins the chain (Resolve's node types).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Conn {
    /// Takes the output of the node before it.
    Serial,
    /// Takes the same input as the node before it; the changes are summed
    /// (parallel mixer).
    Parallel,
    /// Takes the same input as the node before it; its output is composited
    /// on top, keyed by its window (layer mixer).
    Layer,
}

/// A grade node: consecutive effects sharing a `node` label (one corrector
/// with one window and one key mix, as a Resolve node), or one unlabeled
/// effect.
struct Node<'e> {
    fx: Vec<&'e Effect>,
    conn: Conn,
    label: Option<String>,
}

fn conn_of(e: &Effect) -> Conn {
    if is_parallel(e) {
        Conn::Parallel
    } else if e.props.get("layer").is_some_and(|a| a.v.bool()) {
        Conn::Layer
    } else {
        Conn::Serial
    }
}

/// Groups effect lists into nodes. A node never spans two lists (pre-clip
/// grade, the clip's own effects, the shared grade).
fn nodes_of<'e>(segs: &[&[&'e Effect]]) -> Vec<Node<'e>> {
    let mut out: Vec<Node> = vec![];
    for seg in segs {
        let start = out.len();
        for &e in seg.iter() {
            let label = e.props.get("node").map(|a| a.v.str()).filter(|s| !s.trim().is_empty());
            if let Some(l) = &label {
                if out.len() > start && out.last().and_then(|n| n.label.as_ref()) == Some(l) {
                    out.last_mut().unwrap().fx.push(e);
                    continue;
                }
            }
            out.push(Node { fx: vec![e], conn: conn_of(e), label });
        }
    }
    out
}

/// A node's window and key mix: the first effect that sets them.
fn node_window(n: &Node, fcx: &FxCtx) -> (String, f32) {
    let spec = n.fx.iter().map(|e| grade::window_of(e, fcx).0).find(|s| !s.is_empty()).unwrap_or_default();
    let mix = n.fx.first().map(|e| grade::window_of(e, fcx).1).unwrap_or(1.0);
    (spec, mix.clamp(0.0, 1.0))
}

/// Applies one node: a single effect with its own window and mix, or a
/// multi-tool node processed as one (fused into a LUT when every tool is a
/// per-pixel color function) and blended back once by its window and mix.
fn apply_node(n: &Node, lb: &mut LayerBuf, fcx: &FxCtx, masks_list: &[Mask], b: LBounds, m: Transform, scale: f32) {
    if n.fx.len() == 1 {
        apply_effect_windowed(n.fx[0], lb, fcx, masks_list, b, m, scale);
        return;
    }
    let active: Vec<&Effect> = n.fx.iter().copied().filter(|e| e.on).collect();
    if active.is_empty() {
        return;
    }
    let (spec, mix) = node_window(n, fcx);
    if mix <= 1e-5 {
        return;
    }
    let matte = match matte::parse(&spec) {
        Ok(None) => None,
        Ok(Some(x)) => match matte::eval(&x, lb, masks_list, fcx.ev, b, m, scale) {
            Some(mt) => Some(mt),
            None => return,
        },
        Err(_) => return,
    };
    if active.iter().all(|e| grade::fusable(e)) {
        let l = grade::fused(&active, fcx);
        let pm = lb.pm.make_mut();
        match &matte {
            Some(mt) => {
                let Some(r) = mt.bbox else { return };
                l.apply_weighted(pm, Some(&mt.alpha), mix, Some(r));
            }
            None => l.apply(pm, mix),
        }
        return;
    }
    if matte.is_none() && mix >= 0.99999 {
        for e in &active {
            effects::apply(e, lb, fcx);
        }
        return;
    }
    let full = IRect { x: 0, y: 0, w: lb.w() as i32, h: lb.h() as i32 };
    let region = match &matte {
        Some(mt) => match mt.bbox {
            Some(r) => r,
            None => return,
        },
        None => full,
    };
    let reach = active.iter().map(|e| effects::margin(e, fcx.ev, scale).ceil() as i32 + 2).max().unwrap_or(0);
    let sub = region.pad(reach).intersect(&full);
    if sub.is_empty() {
        return;
    }
    let mut tmp = LayerBuf { pm: Pm::Owned(pixel::crop_pixmap(lb.pm.get(), sub)), x: lb.x + sub.x, y: lb.y + sub.y };
    for e in &active {
        effects::apply(e, &mut tmp, fcx);
    }
    let (dx, dy) = (lb.x, lb.y);
    pixel::blend_region(lb.pm.make_mut(), dx, dy, region, &tmp, matte.as_ref().map(|m| m.alpha.as_slice()), mix);
}

/// Layer mixer composite of straight RGB colors (0..1): `top` over `base`.
fn composite_rgb(mode: &str, base: [f32; 3], top: [f32; 3]) -> [f32; 3] {
    let y = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let per = |f: &dyn Fn(f32, f32) -> f32| [f(base[0], top[0]), f(base[1], top[1]), f(base[2], top[2])];
    match mode {
        "add" => per(&|b, t| b + t),
        "subtract" => per(&|b, t| b - t),
        "multiply" => per(&|b, t| b * t),
        "screen" => per(&|b, t| 1.0 - (1.0 - b) * (1.0 - t)),
        "overlay" => per(&|b, t| if b < 0.5 { 2.0 * b * t } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - t) }),
        "hardlight" => per(&|b, t| if t < 0.5 { 2.0 * b * t } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - t) }),
        "softlight" => per(&|b, t| (1.0 - 2.0 * t) * b * b + 2.0 * t * b),
        "darken" => per(&|b, t| b.min(t)),
        "lighten" => per(&|b, t| b.max(t)),
        "difference" => per(&|b, t| (b - t).abs()),
        "luminosity" => {
            let d = y(top) - y(base);
            [base[0] + d, base[1] + d, base[2] + d]
        }
        "color" => {
            let d = y(base) - y(top);
            [top[0] + d, top[1] + d, top[2] + d]
        }
        _ => top,
    }
}

/// Composites a layer node's output (`top`, same size as `dst`) over the
/// chain so far, keyed by `alpha` (its window) times `mix`. Alpha is kept.
fn composite_layer(dst: &mut Pixmap, top: &Pixmap, alpha: Option<&[u8]>, mix: f32, mode: &str) {
    dst.data_mut().par_chunks_mut(4).zip(top.data().par_chunks(4)).enumerate().for_each(|(i, (d, t))| {
        let a = alpha.map(|al| al.get(i).copied().unwrap_or(0) as f32 / 255.0).unwrap_or(1.0) * mix;
        if a <= 0.0 || d[3] == 0 {
            return;
        }
        let (da, ta) = (d[3] as f32, t[3].max(1) as f32);
        let base = [d[0] as f32 / da, d[1] as f32 / da, d[2] as f32 / da];
        let tc = [t[0] as f32 / ta, t[1] as f32 / ta, t[2] as f32 / ta];
        let out = composite_rgb(mode, base, tc);
        for c in 0..3 {
            let v = base[c] + (out[c] - base[c]) * a;
            d[c] = (v.clamp(0.0, 1.0) * da).round() as u8;
        }
    });
}

/// Applies an effect list as a node graph: serial nodes in order; a node
/// followed by parallel nodes reads one input and sums their changes
/// (Resolve's parallel mixer); a node followed by layer nodes reads one
/// input and composites each layer on top by its window (layer mixer).
/// Runs of single per-pixel color effects sharing a window are fused into
/// one LUT pass.
fn apply_fx_list(segs: &[&[&Effect]], lb: &mut LayerBuf, fcx: &FxCtx, masks_list: &[Mask], b: LBounds, m: Transform, scale: f32) {
    let nodes = nodes_of(segs);
    // CC Composite puts the layer as it came in back over what the effects made
    let original = nodes.iter().any(|n| n.fx.iter().any(|e| e.on && e.kind == "cccomposite")).then(|| LayerBuf { pm: Pm::Owned(lb.pm.get().clone()), x: lb.x, y: lb.y });
    let mut i = 0;
    while i < nodes.len() {
        if let (Some(orig), [e]) = (&original, nodes[i].fx.as_slice()) {
            if e.kind == "cccomposite" {
                if e.on {
                    super::fx_more::cc_composite(e, lb, orig, fcx);
                }
                i += 1;
                continue;
            }
        }
        let par = nodes[i + 1..].iter().take_while(|n| n.conn == Conn::Parallel).count();
        let lay = if par == 0 { nodes[i + 1..].iter().take_while(|n| n.conn == Conn::Layer).count() } else { 0 };
        if par + lay > 0 {
            let input = lb.pm.get().clone();
            let (x0, y0) = (lb.x, lb.y);
            apply_node(&nodes[i], lb, fcx, masks_list, b, m, scale);
            for n in &nodes[i + 1..i + 1 + par + lay] {
                let mut tmp = LayerBuf { pm: Pm::Owned(input.clone()), x: x0, y: y0 };
                let same = |p: &Pixmap| p.width() == input.width() && p.height() == input.height();
                if n.conn == Conn::Parallel {
                    apply_node(n, &mut tmp, fcx, masks_list, b, m, scale);
                    if same(lb.pm.get()) && same(tmp.pm.get()) && (lb.x, lb.y, tmp.x, tmp.y) == (x0, y0, x0, y0) {
                        add_delta(lb.pm.make_mut(), tmp.pm.get(), &input);
                    } else {
                        // a tool that grew the buffer can't be summed: run it in series
                        apply_node(n, lb, fcx, masks_list, b, m, scale);
                    }
                    continue;
                }
                // layer node: its tools on the shared input, then composited by its key
                let (spec, mix) = node_window(n, fcx);
                for e in n.fx.iter().filter(|e| e.on) {
                    effects::apply(e, &mut tmp, fcx);
                }
                if !(same(lb.pm.get()) && same(tmp.pm.get()) && (lb.x, lb.y, tmp.x, tmp.y) == (x0, y0, x0, y0)) {
                    apply_node(n, lb, fcx, masks_list, b, m, scale);
                    continue;
                }
                let matte = match matte::parse(&spec) {
                    Ok(None) => None,
                    Ok(Some(x)) => match matte::eval(&x, lb, masks_list, fcx.ev, b, m, scale) {
                        Some(mt) => Some(mt),
                        None => continue,
                    },
                    Err(_) => continue,
                };
                let mode = n.fx.first().and_then(|e| e.props.get("composite")).map(|a| a.v.str()).unwrap_or_else(|| "normal".into());
                composite_layer(lb.pm.make_mut(), tmp.pm.get(), matte.as_ref().map(|mt| mt.alpha.as_slice()), mix, &mode);
            }
            i += 1 + par + lay;
            continue;
        }
        // single-effect serial nodes: fuse runs that share a window
        if nodes[i].fx.len() == 1 {
            let run: Vec<&Effect> = nodes[i..].iter().take_while(|n| n.fx.len() == 1 && n.conn == Conn::Serial).map(|n| n.fx[0]).collect();
            let k = grade::run_len(&run, fcx);
            // the last effect of a run may head a parallel or layer group: leave it out
            let k = if k >= 2 && nodes.get(i + k).is_some_and(|x| x.conn != Conn::Serial) { k - 1 } else { k };
            if k >= 2 {
                apply_fused(&run[..k], lb, fcx, masks_list, b, m, scale);
                i += k;
                continue;
            }
        }
        apply_node(&nodes[i], lb, fcx, masks_list, b, m, scale);
        i += 1;
    }
}

/// One fused grade, weighted in place by its window (no buffer copies).
fn apply_fused(run: &[&Effect], lb: &mut LayerBuf, fcx: &FxCtx, masks_list: &[Mask], b: LBounds, m: Transform, scale: f32) {
    let (spec, _) = grade::window_of(run[0], fcx);
    let matte = match matte::parse(&spec) {
        Ok(None) => None,
        Ok(Some(x)) => match matte::eval(&x, lb, masks_list, fcx.ev, b, m, scale) {
            Some(mt) => Some(mt),
            None => return,
        },
        Err(_) => return,
    };
    let l = grade::fused(run, fcx);
    let pm = lb.pm.make_mut();
    match &matte {
        Some(mt) => {
            let Some(r) = mt.bbox else { return };
            l.apply_weighted(pm, Some(&mt.alpha), 1.0, Some(r));
        }
        None => l.apply(pm, 1.0),
    }
}

/// Applies an effect with its optional mask window (`mask=` expression) and
/// mix. Only the window's bounding box (padded by the effect's reach) is
/// processed and blended back in place, so cost scales with the window.
fn apply_effect_windowed(e: &Effect, lb: &mut LayerBuf, fcx: &FxCtx, masks_list: &[Mask], b: LBounds, m: Transform, scale: f32) {
    // effects drawn along the layer's mask paths (Stroke, Vegas)
    if matches!(e.kind.as_str(), "maskstroke" | "vegas") {
        if e.on {
            super::fx_gen::apply_masked(e, lb, fcx, masks_list, b, m);
        }
        return;
    }
    // Content-Aware Fill: the area to fill is a mask expression
    if e.kind == "contentfill" {
        if e.on {
            let Some(def) = schema::effect("contentfill") else { return };
            let ev = fcx.ev.with_lists(&[def.params]);
            let spec = ev.str(&e.props, "area");
            let hole = match matte::parse(&spec) {
                Ok(Some(x)) => matte::eval(&x, lb, masks_list, fcx.ev, b, m, scale).map(|mt| mt.alpha.clone()),
                _ => None,
            };
            super::fx_more::content_fill(&ev, &e.props, lb, hole, fcx);
        }
        return;
    }
    let Some(def) = schema::effect(&e.kind) else { return };
    if !schema::windowable(def) {
        effects::apply(e, lb, fcx);
        return;
    }
    let amount = e.props.get("mix").map(|a| a.eval(fcx.ev.t, fcx.ev.x).num() as f32).unwrap_or(1.0).clamp(0.0, 1.0);
    if amount <= 0.00001 {
        return;
    }
    let spec = e.props.get("mask").map(|a| a.eval(fcx.ev.t, fcx.ev.x).str()).unwrap_or_default();
    let matte = match matte::parse(&spec) {
        Ok(None) => None,
        Ok(Some(x)) => match matte::eval(&x, lb, masks_list, fcx.ev, b, m, scale) {
            Some(mt) => Some(mt),
            None => return,
        },
        Err(_) => return,
    };
    if amount >= 0.99999 && matte.is_none() {
        effects::apply(e, lb, fcx);
        return;
    }
    let full = IRect { x: 0, y: 0, w: lb.w() as i32, h: lb.h() as i32 };
    let region = match &matte {
        Some(mt) => match mt.bbox {
            Some(r) => r,
            None => return,
        },
        None => full,
    };
    let reach = effects::margin(e, fcx.ev, scale).ceil() as i32 + if def.cat == "color" { 0 } else { 2 };
    let sub = region.pad(reach).intersect(&full);
    if sub.is_empty() {
        return;
    }
    let mut tmp = LayerBuf { pm: Pm::Owned(pixel::crop_pixmap(lb.pm.get(), sub)), x: lb.x + sub.x, y: lb.y + sub.y };
    effects::apply(e, &mut tmp, fcx);
    let (dx, dy) = (lb.x, lb.y);
    pixel::blend_region(lb.pm.make_mut(), dx, dy, region, &tmp, matte.as_ref().map(|m| m.alpha.as_slice()), amount);
}

/// A layer's on-screen geometry at comp time `t`, in comp px: the corners of
/// its content box (after parenting and 3D projection) and its anchor point.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct LayerGeom {
    pub quad: [(f64, f64); 4],
    pub anchor: (f64, f64),
}

impl LayerGeom {
    /// Axis-aligned box (left, top, right, bottom).
    pub fn bbox(&self) -> (f64, f64, f64, f64) {
        let xs = self.quad.iter().map(|p| p.0);
        let ys = self.quad.iter().map(|p| p.1);
        (xs.clone().fold(f64::INFINITY, f64::min), ys.clone().fold(f64::INFINITY, f64::min), xs.fold(f64::NEG_INFINITY, f64::max), ys.fold(f64::NEG_INFINITY, f64::max))
    }
}

/// Geometry of `it` at comp time `t` without rendering it (None for layers with no picture).
pub fn layer_geom(p: &Project, comp: &Comp, it: &Item, t: f64) -> Option<LayerGeom> {
    let g = Geo { p, comp };
    let tl = t - it.start;
    let lists = Geo::lists(it.kind);
    let x0 = g.ectx(it, None);
    let ev0 = Ev::new(tl, &x0, g.vc(), &lists);
    let b = g.bounds(it, &ev0, &x0, tl)?;
    let x = g.ectx(it, Some(b));
    let ev = Ev::new(tl, &x, g.vc(), &lists);
    let w = g.world(it, t, &ev, b);
    let corners = [(b.x, b.y), (b.x + b.w, b.y), (b.x + b.w, b.y + b.h), (b.x, b.y + b.h)];
    let quad = g.screen_corners(it, t, &w, b).unwrap_or_else(|| {
        corners.map(|(cx, cy)| {
            let mut pt = Point::from_xy(cx, cy);
            w.m.map_point(&mut pt);
            (pt.x as f64, pt.y as f64)
        })
    });
    let mut a = Point::from_xy(w.pos.0 as f32, w.pos.1 as f32);
    w.parent.map_point(&mut a);
    Some(LayerGeom { quad, anchor: (a.x as f64, a.y as f64) })
}

#[derive(Clone, Copy)]
struct Extra {
    /// Applied in comp px after the layer's world transform.
    mat: Transform,
    opacity: f32,
    rx: f64,
    ry: f64,
}

impl Extra {
    fn none() -> Extra {
        Extra { mat: Transform::identity(), opacity: 1.0, rx: 0.0, ry: 0.0 }
    }
}

struct World {
    /// layer px -> comp px (2D, includes parent and anchor/content scale)
    m: Transform,
    opacity: f32,
    rx: f64,
    ry: f64,
    z: f64,
    pos: (f64, f64),
    rot: f64,
    /// user scale * content (fit) scale
    sc: (f64, f64),
    anchor: (f64, f64),
    parent: Transform,
    skew: f64,
}

enum Unit<'a> {
    Single(&'a Item, Option<(&'a Transition, bool, f64)>),
    Pair(&'a Item, &'a Item, &'a Transition, f64),
    Adjust(&'a Item, f64),
}

struct CompR<'a> {
    rc: &'a RenderCtx<'a>,
    comp: &'a Comp,
    sx: f32,
    sy: f32,
    ow: i32,
    oh: i32,
    path: String,
    depth: u32,
    /// Lights and shadow casters of the frame being rendered (3D lighting).
    scene: parking_lot::Mutex<Option<std::sync::Arc<light3d::Scene>>>,
    /// comp px -> output px: a scale for a comp rendered on its own; for a collapsed
    /// precomp, the nested layer's whole transform into the parent's output.
    base: Transform,
}

fn blend_of(s: &str) -> BlendMode {
    match s {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "colordodge" => BlendMode::ColorDodge,
        "colorburn" => BlendMode::ColorBurn,
        "hardlight" => BlendMode::HardLight,
        "softlight" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        "add" | "lineardodge" => BlendMode::Plus,
        _ => BlendMode::SourceOver,
    }
}

pub fn composite(out: &mut Pixmap, lb: &LayerBuf, opacity: f32, blend: &str) {
    if opacity <= 0.001 {
        return;
    }
    if pixel::blend_custom(out, lb.pm.get(), lb.x, lb.y, opacity, blend) {
        return;
    }
    match blend_of(blend) {
        BlendMode::SourceOver => src_over(out, lb.pm.get(), lb.x, lb.y, opacity),
        bm => {
            out.draw_pixmap(lb.x, lb.y, lb.pm.get().as_ref(), &PixmapPaint { opacity: opacity.clamp(0.0, 1.0), blend_mode: bm, quality: FilterQuality::Nearest }, Transform::identity(), None);
        }
    }
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn bake_opacity(lb: &mut LayerBuf, op: f32) {
    if op >= 0.999 {
        return;
    }
    let m = (op.clamp(0.0, 1.0) * 255.0) as u8;
    let n = (lb.w() * lb.h()) as usize;
    pixel::apply_alpha_mask(lb.pm.make_mut(), &vec![m; n]);
}

/// Layer geometry that needs no media decoding: content bounds, fit scale and
/// world transforms. Shared by the compositor, align/distribute and the
/// editor's transform overlay, so they measure layers the same way.
#[derive(Clone, Copy)]
pub struct Geo<'a> {
    pub p: &'a Project,
    pub comp: &'a Comp,
}

impl<'a> Geo<'a> {
    pub fn vc(&self) -> VCtx {
        VCtx { cw: self.comp.w as f64, ch: self.comp.h as f64 }
    }

    pub fn ectx(&self, it: &Item, b: Option<LBounds>) -> ExprCtx {
        ExprCtx {
            dur: it.dur,
            fps: self.comp.fps,
            index: 0.0,
            w: b.map(|b| b.w as f64).unwrap_or(0.0),
            h: b.map(|b| b.h as f64).unwrap_or(0.0),
            cw: self.comp.w as f64,
            ch: self.comp.h as f64,
            seed: hash_str(&it.id),
            scope: Some(crate::model::expr::Scope { p: self.p, comp: self.comp, item: it, resolve: resolve_link }),
        }
    }

    pub fn lists(kind: ItemKind) -> [&'static [schema::P]; 2] {
        [schema::item_props(kind), schema::LAYER]
    }

    pub fn media(&self, it: &Item) -> Option<&'a Media> {
        if it.kind != ItemKind::Clip {
            return None;
        }
        self.p.media(it.src.as_deref()?)
    }

    pub fn text_style(&self, it: &Item, ev: &Ev) -> TextStyle {
        let p = &it.props;
        TextStyle {
            family: ev.str(p, "font"),
            weight: ev.num(p, "weight"),
            italic: ev.bool(p, "italic"),
            size: ev.f(p, "size").max(1.0),
            align: match ev.str(p, "align").as_str() {
                "left" => 0,
                "right" => 2,
                _ => 1,
            },
            line_h: ev.f(p, "lineH"),
            tracking: ev.f(p, "tracking"),
            box_w: ev.f(p, "boxW"),
            caps: ev.bool(p, "caps"),
        }
    }

    pub fn text_content(&self, it: &Item, tl: f64, x: &ExprCtx) -> String {
        let s = text::expand_placeholders(it.text.as_deref().unwrap_or(""), tl, x);
        text::decode(&s, it, tl, self.comp.fps)
    }

    /// Content bounds in layer px.
    pub fn bounds(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64) -> Option<LBounds> {
        match it.kind {
            ItemKind::Clip => {
                let m = self.media(it)?;
                if !m.is_visual() {
                    return None;
                }
                Some(LBounds { x: 0.0, y: 0.0, w: m.w.max(1) as f32, h: m.h.max(1) as f32 })
            }
            ItemKind::Comp => {
                let c = self.p.comp(it.src.as_deref()?)?;
                Some(LBounds { x: 0.0, y: 0.0, w: c.w as f32, h: c.h as f32 })
            }
            ItemKind::Solid => Some(LBounds { x: 0.0, y: 0.0, w: ev.f(&it.props, "w").max(1.0), h: ev.f(&it.props, "h").max(1.0) }),
            ItemKind::Adjust => Some(LBounds { x: 0.0, y: 0.0, w: self.comp.w as f32, h: self.comp.h as f32 }),
            ItemKind::Text => {
                let st = self.text_style(it, ev);
                let lay = text::layout(&self.text_content(it, tl, x), &st);
                if lay.glyphs.is_empty() {
                    return None;
                }
                // text on a path: the path's box, with room for the letters
                let op = ev.str(&it.props, "onPath");
                if !op.trim().is_empty() {
                    if let Some(pp) = shapes::parse_svg_path(&op, 1.0, 1.0, 0.0, 0.0) {
                        let b = pp.bounds();
                        let pad = st.size * 1.2;
                        return Some(LBounds { x: b.x() - pad, y: b.y() - pad, w: b.width() + pad * 2.0, h: b.height() + pad * 2.0 });
                    }
                }
                Some(LBounds { x: 0.0, y: 0.0, w: lay.w.max(1.0), h: lay.h.max(1.0) })
            }
            ItemKind::Shape => {
                let sev = ev.with_lists(&[schema::SHAPE_COMMON]);
                let mut r: Option<Rect> = None;
                for s in it.shapes.iter().filter(|s| s.on) {
                    let lev = sev.with_lists(&[schema::shape_props(&s.kind).unwrap_or(&[]), schema::SHAPE_COMMON]);
                    if let Some((b, _)) = shapes::shape_bounds(s, &lev) {
                        r = Some(match r {
                            None => b,
                            Some(o) => Rect::from_ltrb(o.left().min(b.left()), o.top().min(b.top()), o.right().max(b.right()), o.bottom().max(b.bottom())).unwrap_or(o),
                        });
                    }
                }
                let r = r?;
                Some(LBounds { x: r.x(), y: r.y(), w: r.width().max(1.0), h: r.height().max(1.0) })
            }
            ItemKind::Null | ItemKind::Camera | ItemKind::Light => None,
        }
    }

    /// Content (fit) scale for media/comp layers.
    pub fn fit_scale(&self, it: &Item, ev: &Ev, b: &LBounds) -> (f64, f64) {
        if !matches!(it.kind, ItemKind::Clip | ItemKind::Comp) {
            return (1.0, 1.0);
        }
        let fit = ev.str(&it.props, "fit");
        let (cw, ch) = (self.comp.w as f64, self.comp.h as f64);
        let (w, h) = (b.w as f64, b.h as f64);
        match fit.as_str() {
            "fit" | "blur" => {
                let s = (cw / w).min(ch / h);
                (s, s)
            }
            "fill" => {
                let s = (cw / w).max(ch / h);
                (s, s)
            }
            "stretch" => (cw / w, ch / h),
            _ => (1.0, 1.0),
        }
    }

    pub fn find_item(&self, id: &str) -> Option<&'a Item> {
        self.comp.items().find(|i| i.id == id)
    }

    /// Parent chain transform (comp px) at time t.
    pub fn parent_m(&self, it: &Item, t: f64, depth: u32) -> Transform {
        let Some(pid) = &it.parent else { return Transform::identity() };
        if depth > 32 {
            return Transform::identity();
        }
        let Some(p) = self.find_item(pid) else { return Transform::identity() };
        let x = self.ectx(p, None);
        let lists = Self::lists(p.kind);
        let ev = Ev::new(t - p.start, &x, self.vc(), &lists);
        let pos = ev.vec(&p.props, "pos");
        let rot = ev.f(&p.props, "rot") + self.path_angle(p, &ev) as f32;
        let sc = ev.vec(&p.props, "scale");
        let skew = ev.f(&p.props, "skew");
        let local = Transform::from_translate(pos.0 as f32, pos.1 as f32).pre_rotate(rot).pre_concat(Transform::from_skew(skew.to_radians().tan(), 0.0)).pre_scale(sc.0 as f32, sc.1 as f32);
        self.parent_m(p, t, depth + 1).pre_concat(local)
    }

    /// The parent chain as a 4x4 transform: `parent_m` with depth, so 3D
    /// parents turn and move their children in 3D (a camera or light rig on a null).
    pub fn parent4(&self, it: &Item, t: f64, depth: u32) -> light3d::M4 {
        let Some(pid) = &it.parent else { return light3d::M4_ID };
        if depth > 32 {
            return light3d::M4_ID;
        }
        let Some(p) = self.find_item(pid) else { return light3d::M4_ID };
        let x = self.ectx(p, None);
        let lists = Self::lists(p.kind);
        let ev = Ev::new(t - p.start, &x, self.vc(), &lists);
        let pp = &p.props;
        let pos = ev.vec(pp, "pos");
        let sc = ev.vec(pp, "scale");
        let rot = ev.num(pp, "rot") + self.path_angle(p, &ev);
        let local = light3d::m4_mul(
            &light3d::translate4(pos.0, pos.1, ev.num(pp, "z")),
            &light3d::m4_mul(&light3d::rot4(ev.num(pp, "rx"), ev.num(pp, "ry"), rot), &light3d::m4_mul(&light3d::skew4(ev.num(pp, "skew")), &light3d::scale4(sc.0, sc.1, 1.0))),
        );
        light3d::m4_mul(&self.parent4(p, t, depth + 1), &local)
    }

    /// Auto-orient along path: the direction the layer moves in (degrees), or
    /// 0 when it isn't set. Where it stands still it keeps its last direction.
    pub fn path_angle(&self, it: &Item, ev: &Ev) -> f64 {
        if !it.props.get("autoOrient").is_some_and(|a| a.v.str() == "path") {
            return 0.0;
        }
        let dt = 0.5 / self.comp.fps.max(1.0);
        let dir = |t: f64| -> Option<f64> {
            let (a, b) = (ev.with_t(t - dt).vec(&it.props, "pos"), ev.with_t(t + dt).vec(&it.props, "pos"));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            (dx.hypot(dy) > 1e-6).then(|| dy.atan2(dx).to_degrees())
        };
        for k in 0..60 {
            let back = ev.t - k as f64 * dt * 4.0;
            if let Some(d) = dir(back) {
                return d;
            }
            if let Some(d) = dir(ev.t + k as f64 * dt * 4.0) {
                return d;
            }
        }
        0.0
    }

    /// A 3D layer's corners in the world: its own transform (After Effects
    /// order: position, rotation X then Y then Z, skew, scale, anchor) under
    /// its parents. `ex` adds rotation (transitions); auto-orient towards the
    /// camera turns it to face `cam`.
    fn world_plane(&self, it: &Item, t: f64, w: &World, b: LBounds, ex: (f64, f64), cam: Option<&Cam>) -> Plane {
        use light3d::{m4_mul, rot4, scale4, skew4, translate4};
        let facing = it.props.get("autoOrient").is_some_and(|a| a.v.str() == "camera");
        let rot = match (facing, cam) {
            (true, Some(c)) => m4_mul(&light3d::basis4(c.right, c.down, c.fwd), &rot4(0.0, 0.0, w.rot)),
            _ => rot4(w.rx + ex.0, w.ry + ex.1, w.rot),
        };
        let local = m4_mul(
            &translate4(w.pos.0, w.pos.1, w.z),
            &m4_mul(&rot, &m4_mul(&skew4(w.skew), &m4_mul(&scale4(w.sc.0, w.sc.1, 1.0), &translate4(-w.anchor.0, -w.anchor.1, 0.0)))),
        );
        let m = m4_mul(&self.parent4(it, t, 0), &local);
        let corners = [(b.x, b.y), (b.x + b.w, b.y), (b.x + b.w, b.y + b.h), (b.x, b.y + b.h)];
        Plane { c: corners.map(|(x, y)| light3d::m4_point(&m, (x as f64, y as f64, 0.0))) }
    }

    /// A light layer at comp time t.
    pub fn light(&self, it: &Item, t: f64) -> light3d::Light {
        use light3d::LightKind;
        let x = self.ectx(it, None);
        let lists = Self::lists(ItemKind::Light);
        let ev = Ev::new(t - it.start, &x, self.vc(), &lists);
        let p = &it.props;
        let pos = ev.vec(p, "pos");
        let lp = light3d::m4_point(&self.parent4(it, t, 0), (pos.0, pos.1, ev.num(p, "z")));
        let q = ev.vec(p, "poi");
        let target = (q.0, q.1, ev.num(p, "poiZ"));
        let kind = match ev.str(p, "type").as_str() {
            "parallel" => LightKind::Parallel,
            "point" => LightKind::Point,
            "ambient" => LightKind::Ambient,
            _ => LightKind::Spot,
        };
        let c = ev.color(p, "color");
        light3d::Light {
            kind,
            pos: lp,
            dir: light3d::unit(light3d::sub(target, lp)),
            color: [c.r, c.g, c.b],
            intensity: ev.f(p, "intensity") / 100.0,
            cone: (ev.num(p, "cone") / 2.0).to_radians(),
            feather: (ev.num(p, "feather") / 100.0).clamp(0.0, 1.0),
            falloff: match ev.str(p, "falloff").as_str() {
                "smooth" => 1,
                "inverse" => 2,
                _ => 0,
            },
            radius: ev.num(p, "radius"),
            falloff_dist: ev.num(p, "falloffDist"),
            shadows: ev.bool(p, "shadows"),
            darkness: (ev.f(p, "darkness") / 100.0).clamp(0.0, 1.0),
            diffusion: ev.num(p, "diffusion"),
        }
    }

    fn world(&self, it: &Item, t: f64, ev: &Ev, b: LBounds) -> World {
        let p = &it.props;
        let pos = ev.vec(p, "pos");
        let us = ev.vec(p, "scale");
        let fs = self.fit_scale(it, ev, &b);
        let sc = (us.0 * fs.0, us.1 * fs.1);
        let rot = ev.num(p, "rot") + self.path_angle(it, ev);
        let an = ev.vec(p, "anchor");
        let anchor = (b.x as f64 + an.0 * b.w as f64, b.y as f64 + an.1 * b.h as f64);
        let skew = ev.f(p, "skew");
        let parent = self.parent_m(it, t, 0);
        let m = parent
            .pre_translate(pos.0 as f32, pos.1 as f32)
            .pre_rotate(rot as f32)
            .pre_concat(Transform::from_skew(skew.to_radians().tan(), 0.0))
            .pre_scale(sc.0 as f32, sc.1 as f32)
            .pre_translate(-anchor.0 as f32, -anchor.1 as f32);
        World { m, opacity: ev.f(p, "opacity").clamp(0.0, 1.0), rx: ev.num(p, "rx"), ry: ev.num(p, "ry"), z: ev.num(p, "z"), pos, rot, sc, anchor, parent, skew: skew as f64 }
    }

    /// Projected corners (comp px) of a 3D layer, or None for a 2D layer.
    fn screen_corners(&self, it: &Item, t: f64, w: &World, b: LBounds) -> Option<[(f64, f64); 4]> {
        let cam = self.camera(t);
        if !self.is_3d(it, w, cam.is_some()) {
            return None;
        }
        let cam = cam.unwrap_or_else(|| Cam::default_for(self.comp.w as f64, self.comp.h as f64));
        let pl = self.world_plane(it, t, w, b, (0.0, 0.0), Some(&cam));
        let mut q = [(0.0, 0.0); 4];
        for (i, c) in pl.c.iter().enumerate() {
            q[i] = cam.project(*c)?;
        }
        Some(q)
    }

    /// True when a layer is drawn in 3D: rotated in X/Y, given depth, or switched to 3D while a camera is active.
    fn is_3d(&self, it: &Item, w: &World, camera: bool) -> bool {
        w.rx.abs() > 1e-6 || w.ry.abs() > 1e-6 || w.z.abs() > 1e-6 || (camera && it.props.get("3d").is_some_and(|a| a.v.bool()))
    }

    /// The active camera at comp time t: the topmost visible camera layer.
    pub fn camera(&self, t: f64) -> Option<Cam> {
        let it = self.comp.vtracks().filter(|tr| !tr.hidden).flat_map(|tr| tr.items.iter()).filter(|i| i.kind == ItemKind::Camera && !i.off && i.contains(t)).last()?;
        let (cw, ch) = (self.comp.w as f64, self.comp.h as f64);
        let x = self.ectx(it, None);
        let lists = Self::lists(ItemKind::Camera);
        let ev = Ev::new(t - it.start, &x, self.vc(), &lists);
        let p = &it.props;
        let zoom = Some(ev.num(p, "zoom")).filter(|z| *z > 0.0).unwrap_or(cw * 0.926);
        let pos = ev.vec(p, "pos");
        // a camera parented to a null follows it; a 3D parent (a rig) also turns it
        let par = self.parent4(it, t, 0);
        let eye = light3d::m4_point(&par, (pos.0, pos.1, ev.num(p, "z") - zoom));
        let aim = ev.bool(p, "aim");
        let poi = aim.then(|| {
            let q = ev.vec(p, "poi");
            (q.0, q.1, ev.num(p, "poiZ"))
        });
        let mut cam = Cam::new(eye, poi, ev.num(p, "rx"), ev.num(p, "ry"), ev.num(p, "rot"), zoom, cw, ch);
        if !aim && !light3d::is_flat(&par) {
            let r = |v: light3d::V3| light3d::unit(light3d::m4_dir(&par, v));
            (cam.right, cam.down, cam.fwd) = (r(cam.right), r(cam.down), r(cam.fwd));
        }
        if ev.bool(p, "dof") {
            let f = ev.num(p, "focus");
            cam.dof = Some((if f > 0.0 { f } else { zoom }, ev.num(p, "aperture").max(0.0), ev.num(p, "blurLevel").max(0.0) / 100.0));
        }
        Some(cam)
    }

    /// Camera-space depth of a 3D layer's center (None for 2D layers), for sorting.
    fn depth(&self, it: &Item, t: f64, cam: &Cam, camera: bool) -> Option<f64> {
        let tl = t - it.start;
        let x = self.ectx(it, None);
        let lists = Self::lists(it.kind);
        let ev = Ev::new(tl, &x, self.vc(), &lists);
        let p = &it.props;
        let z = ev.num(p, "z");
        let flat = ev.num(p, "rx").abs() < 1e-6 && ev.num(p, "ry").abs() < 1e-6 && z.abs() < 1e-6;
        if flat && !(camera && ev.bool(p, "3d")) {
            return None;
        }
        if let Some(b) = self.bounds(it, &ev, &x, tl) {
            let xb = self.ectx(it, Some(b));
            let evb = Ev::new(tl, &xb, self.vc(), &lists);
            let w = self.world(it, t, &evb, b);
            return Some(cam.depth(self.world_plane(it, t, &w, b, (0.0, 0.0), Some(cam)).center()));
        }
        let pos = ev.vec(p, "pos");
        Some(cam.depth(light3d::m4_point(&self.parent4(it, t, 0), (pos.0, pos.1, z))))
    }
}

impl<'a> CompR<'a> {
    fn g(&self) -> Geo<'a> {
        Geo { p: self.rc.p, comp: self.comp }
    }

    fn out_t(&self) -> Transform {
        self.base
    }

    /// The nested comp's time shown by a precomp layer at its local time `tl`:
    /// speed, time remap, Time-Reverse, Freeze Frame and Preserve Frame Rate.
    fn nested_time(&self, it: &Item, c: &Comp, tl: f64, ev: &Ev) -> f64 {
        let flag = |k: &str| it.props.get(k).is_some_and(|a| a.v.bool());
        let tl = if flag("hold") {
            0.0
        } else if flag("reverse") {
            (it.dur - tl - 1.0 / self.comp.fps.max(1.0)).max(0.0)
        } else {
            tl
        };
        let mut ct = it.src_in + tl * it.speed();
        if let Some(r) = it.props.get("remap") {
            if r.is_animated() {
                ct = ev.with_t(tl).num(&it.props, "remap");
            }
        }
        let fps = it.props.get("fps").map(|a| a.v.num()).unwrap_or(0.0);
        if fps > 0.0 {
            ct = ((ct * fps) + 1e-6).floor() / fps;
        }
        let _ = c;
        ct
    }

    /// The nested comp with this instance's Essential Properties applied (None when
    /// it sets none): values are read at the instance's time and set on the layers inside.
    fn exposed_comp(&self, c: &Comp, it: &Item, ev: &Ev) -> Option<Comp> {
        if c.exposed.is_empty() || !it.props.keys().any(|k| k.starts_with('@')) {
            return None;
        }
        let mut cc = c.clone();
        for e in &c.exposed {
            let Some(a) = it.props.get(&e.key()) else { continue };
            let v = a.eval(ev.t, ev.x);
            let Some(inner) = cc.tracks.iter_mut().flat_map(|t| t.items.iter_mut()).find(|i| i.id == e.item) else { continue };
            match &e.sub {
                Some(sid) => {
                    let subs = inner.fx.iter_mut().chain(inner.shapes.iter_mut()).chain(inner.masks.iter_mut()).chain(inner.anims.iter_mut());
                    if let Some(s) = subs.into_iter().find(|f| &f.id == sid) {
                        s.props.insert(e.prop.clone(), crate::model::anim::Anim::new(v));
                    }
                }
                None if e.prop == "text" => inner.text = Some(v.str()),
                None => {
                    inner.props.insert(e.prop.clone(), crate::model::anim::Anim::new(v));
                }
            }
        }
        Some(cc)
    }

    /// A collapsed precomp layer that draws its layers straight onto the frame (their
    /// blend modes reaching the layers below): nothing on the layer needs it as one
    /// image (no effects, masks, matte, transition, opacity, blend mode, 3D or motion blur).
    /// Returns the child's comp -> output transform.
    fn direct_collapse(&self, it: &Item, t: f64) -> Option<Transform> {
        if it.kind != ItemKind::Comp || !it.props.get("collapse").is_some_and(|a| a.v.bool()) {
            return None;
        }
        let on_fx = fx_enabled(it) && it.fx.iter().any(|e| e.on);
        let flag = |k: &str| it.props.get(k).is_some_and(|a| a.v.bool());
        if on_fx || !it.masks.is_empty() || it.matte.is_some() || it.tin.is_some() || it.tout.is_some() || flag("mblur") || flag("preserve") || it.grade.is_some() || it.pregrade.is_some() {
            return None;
        }
        let tl = t - it.start;
        let lists = Self::lists(it.kind);
        let x0 = self.ectx(it, None);
        let ev0 = Ev::new(tl, &x0, self.vc(), &lists);
        let b = self.bounds(it, &ev0, &x0, tl)?;
        let x = self.ectx(it, Some(b));
        let ev = Ev::new(tl, &x, self.vc(), &lists);
        let w = self.world(it, t, &ev, b);
        if (w.opacity - 1.0).abs() > 1e-4 || ev.str(&it.props, "blend") != "normal" || self.has_3d(it, &w, &Extra::none(), true) {
            return None;
        }
        Some(self.out_t().pre_concat(w.m))
    }

    /// A child renderer for a collapsed precomp: the frame of this comp, `base` mapping
    /// the child's comp px into it.
    fn collapsed_child<'c>(&'c self, it: &Item, c: &'c Comp, base: Transform) -> CompR<'c> {
        let s = Self::max_scale(&base).max(1e-4);
        CompR { rc: self.rc, comp: c, sx: s, sy: s, ow: self.ow, oh: self.oh, path: format!("{}{}/", self.path, it.id), depth: self.depth + 1, scene: Default::default(), base }
    }

    /// Draws a collapsed precomp's layers straight onto `out` (see `direct_collapse`).
    fn render_collapsed_onto(&self, it: &Item, t: f64, base: Transform, out: &mut Pixmap) -> Result<()> {
        let Some(c) = it.src.as_deref().and_then(|s| self.rc.p.comp(s)) else { return Ok(()) };
        if self.depth > 16 {
            return Ok(());
        }
        let tl = t - it.start;
        let lists = Self::lists(it.kind);
        let x = self.ectx(it, None);
        let ev = Ev::new(tl, &x, self.vc(), &lists);
        let ct = self.nested_time(it, c, tl, &ev);
        let owned = self.exposed_comp(c, it, &ev);
        let c = owned.as_ref().unwrap_or(c);
        let child = self.collapsed_child(it, c, base);
        child.render_layers(ct, out)
    }

    fn out_rect(&self) -> IRect {
        IRect { x: 0, y: 0, w: self.ow, h: self.oh }
    }

    fn vc(&self) -> VCtx {
        self.g().vc()
    }

    fn ectx(&self, it: &Item, b: Option<LBounds>) -> ExprCtx {
        self.g().ectx(it, b)
    }

    fn lists(kind: ItemKind) -> [&'static [schema::P]; 2] {
        Geo::lists(kind)
    }

    fn media(&self, it: &Item) -> Option<&'a Media> {
        self.g().media(it)
    }

    fn text_style(&self, it: &Item, ev: &Ev) -> TextStyle {
        self.g().text_style(it, ev)
    }

    fn text_content(&self, it: &Item, tl: f64, x: &ExprCtx) -> String {
        self.g().text_content(it, tl, x)
    }

    fn bounds(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64) -> Option<LBounds> {
        self.g().bounds(it, ev, x, tl)
    }

    fn fit_scale(&self, it: &Item, ev: &Ev, b: &LBounds) -> (f64, f64) {
        self.g().fit_scale(it, ev, b)
    }

    fn find_item(&self, id: &str) -> Option<&'a Item> {
        self.g().find_item(id)
    }

    fn world(&self, it: &Item, t: f64, ev: &Ev, b: LBounds) -> World {
        self.g().world(it, t, ev, b)
    }

    /// Max scale factor of a transform (for choosing raster resolutions).
    fn max_scale(m: &Transform) -> f32 {
        let sx = (m.sx * m.sx + m.ky * m.ky).sqrt();
        let sy = (m.kx * m.kx + m.sy * m.sy).sqrt();
        sx.max(sy)
    }

    /// Source time (seconds) for a clip at item-local time.
    fn src_time(it: &Item, tl: f64, ev: &Ev, media_fps: f64) -> f64 {
        if it.props.get("hold").map(|a| a.v.bool()).unwrap_or(false) {
            return it.src_in;
        }
        if let Some(r) = it.props.get("remap") {
            if r.is_animated() {
                let v = ev.num(&it.props, "remap");
                if v >= 0.0 {
                    return v;
                }
            }
        }
        let sp = it.speed();
        if it.reversed() {
            it.src_in + (it.dur - tl) * sp - 0.5 / media_fps.max(1.0)
        } else {
            it.src_in + tl * sp
        }
    }

    /// Raster source for media/comp layers, decoded at roughly `need` px per layer px.
    fn raster(&self, it: &Item, tl: f64, ev: &Ev, need: f32, quantize: bool) -> Result<Option<FrameRef>> {
        match it.kind {
            ItemKind::Clip => {
                let Some(m) = self.media(it) else { return Ok(None) };
                // decode at the needed size (ffmpeg's SIMD scaler also does upscales);
                // snap near-exact sizes so common cases hit the zero-copy path, else
                // quantize to limit decoder restarts while a layer zooms
                let max_px = 8192.0 / m.w.max(m.h).max(1) as f32;
                let mut ds = need.clamp(0.02, 4.0f32.min(max_px));
                if quantize {
                    ds = if ds < 1.0 { (ds * 16.0).ceil() / 16.0 } else { (ds * 8.0).ceil() / 8.0 };
                }
                if m.kind == MediaKind::Image {
                    ds = ds.min(1.0);
                }
                let dw = ((m.w as f32 * ds).round() as u32).max(2);
                let dh = ((m.h as f32 * ds).round() as u32).max(2);
                let (dw, dh) = if m.kind == MediaKind::Video { ((dw + 1) / 2 * 2, (dh + 1) / 2 * 2) } else { (dw, dh) };
                // the file is gone (moved, deleted, a drive unplugged): previews show where it
                // was, like Premiere's Media Offline, instead of failing the whole frame; an
                // export stops and names the clip
                if m.is_visual() && !std::path::Path::new(&m.path).exists() {
                    if self.rc.draft {
                        return Ok(Some(offline_frame(dw, dh)));
                    }
                    anyhow::bail!("clip {} uses {} ({}), whose file is missing: {} (relink it with `relink {} <new path>`)", it.id, m.id, m.name, m.path, m.id);
                }
                let decoded = (|| -> Result<Option<FrameRef>> { match m.kind {
                    MediaKind::Image => Ok(Some(self.rc.frames.image(&m.path, dw, dh)?)),
                    MediaKind::Svg => {
                        let k = need.clamp(0.05, 4.0);
                        let (sw, sh) = (((m.w as f32 * k).round() as u32).max(1), ((m.h as f32 * k).round() as u32).max(1));
                        Ok(Some(self.rc.frames.svg(&m.path, sw, sh)?))
                    }
                    MediaKind::Video => {
                        let sp = it.speed();
                        let remapped = it.props.get("remap").map(|a| a.is_animated()).unwrap_or(false);
                        let rate = if remapped { m.fps.max(1.0) } else { self.comp.fps / sp };
                        // the input color transform runs first, on the source's own bit depth
                        let ffv = if fx_enabled(it) { effects::ff_filters(&it.fx) } else { String::new() };
                        let input = super::colorspace::decode_filter(&ev.str(&it.props, "input"), &m.color);
                        let vf = input.into_iter().chain((!ffv.is_empty()).then(|| ffv.clone())).collect::<Vec<_>>().join(",");
                        let mut spec = ReaderSpec {
                            path: m.path.clone(),
                            w: dw,
                            h: dh,
                            rate,
                            vf,
                            alpha: m.alpha,
                            hw: self.rc.frames.hw_for(m),
                            src_dur: m.dur,
                            start: 0.0,
                            interp: ev.str(&it.props, "interp"),
                        };
                        // previews decode the proxy when there is one (decode-time FFmpeg
                        // effects work in source pixels, so those clips keep the original)
                        let mut shift = 0.0;
                        if self.rc.draft && ffv.is_empty() {
                            if let Some((p, offset)) = self.rc.frames.proxies.as_ref().and_then(|px| px.for_preview(m, dw)) {
                                spec.path = p;
                                spec.hw = false; // a small H.264 proxy decodes faster on the CPU
                                shift = offset;
                            }
                        }
                        // still images and graphics never have an offset; only probe real video
                        if m.gfx.is_none() {
                            spec.start = self.rc.frames.video_start(&spec.path);
                        }
                        let src_t = Self::src_time(it, tl, ev, m.fps);
                        let st = (src_t - shift).max(0.0);
                        if it.props.get("hold").map(|a| a.v.bool()).unwrap_or(false) {
                            return Ok(Some(self.stabilized(it, ev, src_t, self.rc.frames.video_still(&spec, st)?)));
                        }
                        let owner = format!("{}{}", self.path, it.id);
                        Ok(Some(self.stabilized(it, ev, src_t, self.rc.frames.video(&owner, &spec, st)?)))
                    }
                    MediaKind::Audio => Ok(None),
                } })();
                decoded.map_err(|e| e.context(format!("clip {} ({})", it.id, m.name)))
            }
            ItemKind::Comp => {
                let Some(c) = it.src.as_deref().and_then(|s| self.rc.p.comp(s)) else { return Ok(None) };
                if self.depth > 16 {
                    return Ok(None);
                }
                let ct = self.nested_time(it, c, tl, ev);
                let owned = self.exposed_comp(c, it, ev);
                let c = owned.as_ref().unwrap_or(c);
                let k = need.clamp(0.05, 2.0).min(8192.0 / c.w.max(c.h) as f32);
                let (w, h) = (((c.w as f32 * k).round() as u32).max(2), ((c.h as f32 * k).round() as u32).max(2));
                let mut pm = Pixmap::new(w, h).ok_or_else(|| anyhow!("bad nested size"))?;
                let (sx, sy) = (w as f32 / c.w as f32, h as f32 / c.h as f32);
                let child = CompR { rc: self.rc, comp: c, sx, sy, ow: w as i32, oh: h as i32, path: format!("{}{}/", self.path, it.id), depth: self.depth + 1, scene: Default::default(), base: Transform::from_scale(sx, sy) };
                child.render(ct, &mut pm)?;
                Ok(Some(std::sync::Arc::new(pm)))
            }
            _ => Ok(None),
        }
    }

    /// The Warp Stabilizer's correction of a decoded frame at source time `src_t`.
    fn stabilized(&self, it: &Item, ev: &Ev, src_t: f64, f: FrameRef) -> FrameRef {
        if !fx_enabled(it) {
            return f;
        }
        let Some(e) = it.fx.iter().find(|e| e.on && e.kind == "warpstab") else { return f };
        let Some(def) = schema::effect("warpstab") else { return f };
        let pev = ev.with_lists(&[def.params]);
        let p = &e.props;
        let key = pev.str(p, "key");
        let Some(s) = self.rc.p.stabs.get(&key) else { return f };
        let prm = super::stab::Params::parse(pev.num(p, "smooth"), &pev.str(p, "method"), &pev.str(p, "result"), &pev.str(p, "framing"), pev.num(p, "maxscale"), pev.num(p, "scale"));
        let c = super::stab::corrections(&key, s, &prm);
        let h = c.at(src_t);
        std::sync::Arc::new(super::stab::warp(&f, &h, c.crop, c.fill))
    }

    /// True when the layer's scale can change over time (decode size must then be quantized).
    fn zooming(&self, it: &Item) -> bool {
        let mut cur = Some(it);
        let mut depth = 0;
        while let Some(i) = cur {
            if ["scale", "rx", "ry", "z"].iter().any(|k| i.props.get(*k).map(|a| a.is_animated()).unwrap_or(false)) {
                return true;
            }
            cur = i.parent.as_deref().and_then(|p| self.find_item(p));
            depth += 1;
            if depth > 32 {
                break;
            }
        }
        false
    }

    fn is_raster(it: &Item) -> bool {
        matches!(it.kind, ItemKind::Clip | ItemKind::Comp)
    }

    /// Draws vector content (text/shape/solid) with transform `m` (layer px -> buffer px).
    fn draw_vector(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64, pm: &mut Pixmap, m: Transform, scale: f32) {
        let p = &it.props;
        match it.kind {
            ItemKind::Solid => {
                let (w, h) = (ev.f(p, "w"), ev.f(p, "h"));
                if let Some(path) = shapes::rounded_rect_path(w / 2.0, h / 2.0, w, h, ev.f(p, "radius")) {
                    let b = Rect::from_xywh(0.0, 0.0, w.max(1.0), h.max(1.0)).unwrap();
                    let paint = shapes::paint_for(ev.color(p, "color"), ev.color(p, "color2"), &ev.str(p, "gradType"), ev.f(p, "gradAngle"), b, 1.0);
                    pm.fill_path(&path, &paint, FillRule::Winding, m, None);
                }
            }
            ItemKind::Shape => {
                for s in it.shapes.iter().filter(|s| s.on) {
                    let lev = ev.with_lists(&[schema::shape_props(&s.kind).unwrap_or(&[]), schema::SHAPE_COMMON]);
                    shapes::draw_shape(pm, s, &lev, m, 1.0);
                }
            }
            ItemKind::Text => self.draw_text(it, ev, x, tl, pm, m, scale),
            _ => {}
        }
    }

    fn draw_text(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64, pm: &mut Pixmap, m: Transform, scale: f32) {
        let p = &it.props;
        let st = self.text_style(it, ev);
        let content = self.text_content(it, tl, x);
        let lay = text::layout(&content, &st);
        if lay.glyphs.is_empty() {
            return;
        }
        let color = ev.color(p, "color");
        let color2 = ev.color(p, "color2");
        let stroke_c = ev.color(p, "stroke");
        let sw = ev.f(p, "strokeW");
        let bg = ev.color(p, "bg");
        let bounds = Rect::from_xywh(0.0, 0.0, lay.w.max(1.0), lay.h.max(1.0)).unwrap();
        // text on a path (After Effects' Path Options)
        let on_path = ev.str(p, "onPath");
        let track = if on_path.trim().is_empty() { None } else { shapes::parse_svg_path(&on_path, 1.0, 1.0, 0.0, 0.0).map(|pp| super::pathops::ArcTable::new(&pp)).filter(|t| !t.is_empty()) };
        let (path_off, perp) = (ev.f(p, "pathOffset"), ev.bool(p, "pathPerp"));
        if bg.a > 0.0 && track.is_none() {
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            paint.set_color(bg.to_skia());
            let rad = ev.f(p, "bgRadius");
            for r in text::bg_rects(&lay, ev.f(p, "bgPad"), ev.str(p, "bgMode") == "block") {
                if let Some(path) = text::rounded_rect(r, rad) {
                    pm.fill_path(&path, &paint, FillRule::Winding, m, None);
                }
            }
        }
        let states = text::glyph_states(&lay, it, tl, x.seed);
        let reveal = ev.f(p, "reveal").clamp(0.0, 1.0);
        let n_vis = if reveal >= 0.9999 { usize::MAX } else { (reveal * lay.n_chars as f32 + 1e-4).floor() as usize };
        let animated = states.iter().any(|s| !s.is_identity()) || n_vis != usize::MAX || track.is_some();
        let stroke = Stroke { width: sw * 2.0, line_join: resvg::tiny_skia::LineJoin::Round, line_cap: resvg::tiny_skia::LineCap::Round, ..Default::default() };
        let has_stroke = stroke_c.a > 0.0 && sw > 0.0;
        if !animated {
            if let Some(path) = &lay.combined {
                if has_stroke {
                    let mut sp = Paint { anti_alias: true, ..Default::default() };
                    sp.set_color(stroke_c.to_skia());
                    pm.stroke_path(path, &sp, &stroke, m, None);
                }
                if color.a > 0.0 {
                    let paint = shapes::paint_for(color, color2, "linear", 90.0, bounds, 1.0);
                    pm.fill_path(path, &paint, FillRule::Winding, m, None);
                }
            }
        } else {
            let (bx, by) = (0, 0);
            let _ = (bx, by);
            for (gi, g) in lay.glyphs.iter().enumerate() {
                let Some(path) = &g.path else { continue };
                if g.ch != usize::MAX && g.ch >= n_vis {
                    continue;
                }
                let s = &states[gi];
                if s.opacity <= 0.002 {
                    continue;
                }
                let gt = text::glyph_transform(&lay, gi, s, st.align);
                let gm = match &track {
                    Some(tb) => {
                        let line = &lay.lines[g.line];
                        let l = tb.len();
                        let start = match st.align {
                            0 => 0.0,
                            2 => l - line.w,
                            _ => (l - line.w) / 2.0,
                        } + path_off / 100.0 * l;
                        let ((px, py), ang) = tb.at(start + (g.cx - line.x));
                        let mut pt = Transform::from_translate(px, py);
                        if perp {
                            pt = pt.pre_rotate(ang.to_degrees());
                        }
                        m.pre_concat(pt.pre_translate(-g.cx, -(line.top + line.h / 2.0))).pre_concat(gt)
                    }
                    None => m.pre_concat(gt),
                };
                let base = match s.color {
                    Some((c, a)) => color.lerp(&c, a),
                    None => color,
                };
                let draw = |target: &mut Pixmap, tm: Transform| {
                    if has_stroke {
                        let mut sp = Paint { anti_alias: true, ..Default::default() };
                        sp.set_color(stroke_c.with_alpha(stroke_c.a * s.opacity).to_skia());
                        target.stroke_path(path, &sp, &stroke, tm, None);
                    }
                    if base.a > 0.0 {
                        let c2 = if s.color.is_some() { Color::TRANSPARENT } else { color2 };
                        let paint = shapes::paint_for(base, c2, "linear", 90.0, bounds, s.opacity);
                        target.fill_path(path, &paint, FillRule::Winding, tm, None);
                    }
                };
                let blur = s.blur * scale;
                if blur > 0.5 {
                    // blur this glyph in its own small buffer
                    let pb = path.bounds();
                    let pad = sw * 2.0 + blur * 2.0;
                    let mut pts = [Point::from_xy(pb.left() - pad, pb.top() - pad), Point::from_xy(pb.right() + pad, pb.top() - pad), Point::from_xy(pb.right() + pad, pb.bottom() + pad), Point::from_xy(pb.left() - pad, pb.bottom() + pad)];
                    gm.map_points(&mut pts);
                    let r = IRect::bound(&pts.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()).pad((blur * 2.0) as i32).intersect(&IRect { x: 0, y: 0, w: pm.width() as i32, h: pm.height() as i32 });
                    if r.is_empty() {
                        continue;
                    }
                    let mut tmp = pixel::new_pixmap(r.w as u32, r.h as u32);
                    draw(&mut tmp, Transform::from_translate(-r.x as f32, -r.y as f32).pre_concat(gm));
                    blur_pixmap(&mut tmp, blur / 2.0, 0);
                    src_over(pm, &tmp, r.x, r.y, 1.0);
                } else {
                    draw(pm, gm);
                }
            }
        }
        let sh = ev.color(p, "shadow");
        if sh.a > 0.0 {
            let (dx, dy) = (ev.f(p, "shadowX") * scale, ev.f(p, "shadowY") * scale);
            effects::drop_shadow(pm, sh, dx, dy, ev.f(p, "shadowBlur") * scale / 2.0);
        }
    }

    /// Extra layer-space margin (px) for vector content (strokes, shadows, animators).
    fn vector_margin(&self, it: &Item, ev: &Ev) -> f32 {
        let p = &it.props;
        match it.kind {
            ItemKind::Text => {
                let mut m = ev.f(p, "strokeW") * 2.0 + 4.0;
                if ev.color(p, "bg").a > 0.0 {
                    m += ev.f(p, "bgPad") * 1.2;
                }
                if ev.color(p, "shadow").a > 0.0 {
                    m += ev.f(p, "shadowX").abs().max(ev.f(p, "shadowY").abs()) + ev.f(p, "shadowBlur") * 2.0;
                }
                let size = ev.f(p, "size");
                for a in it.anims.iter().filter(|a| a.on) {
                    let g = |k: &str| a.props.get(k).map(|v| v.v.num() as f32).unwrap_or(0.0);
                    let sc = a.props.get("scale").map(|v| v.v.num() as f32).unwrap_or(1.0);
                    m += g("x").abs() + g("y").abs() + g("blur") * 2.0 + size * (sc - 1.0).abs() * 1.5 + g("tracking").abs() * 20.0;
                    if a.props.get("rot").is_some() {
                        m += size;
                    }
                }
                m
            }
            ItemKind::Shape => {
                let mut m: f32 = 2.0;
                for s in &it.shapes {
                    m = m.max(s.props.get("strokeW").map(|v| v.v.num() as f32).unwrap_or(0.0) + 2.0);
                }
                m
            }
            _ => 1.0,
        }
    }

    fn fx_margin(&self, it: &Item, ev: &Ev, scale: f32) -> i32 {
        it.fx.iter().map(|e| effects::margin(e, ev, scale)).sum::<f32>().ceil() as i32
    }

    fn has_3d(&self, it: &Item, w: &World, ex: &Extra, camera: bool) -> bool {
        self.g().is_3d(it, w, camera) || ex.rx.abs() > 1e-6 || ex.ry.abs() > 1e-6
    }

    fn cornerpin<'b>(it: &'b Item) -> Option<&'b Effect> {
        it.fx.iter().find(|e| e.on && e.kind == "cornerpin")
    }

    /// Renders an item into an output-space layer buffer (before opacity/blend).
    /// Time effects run here: posterize time quantizes the layer's clock and
    /// echo composites it with copies of its earlier frames.
    fn render_item(&self, it: &Item, t: f64, ex: &Extra) -> Result<Option<(LayerBuf, f32, String)>> {
        if !fx_enabled(it) {
            return self.render_item_motion(it, t, ex);
        }
        let t = match it.fx.iter().find(|e| e.on && e.kind == "posterizetime") {
            Some(e) => {
                let fps = e.props.get("fps").map(|a| a.v.num()).unwrap_or(12.0).clamp(0.1, 240.0);
                it.start + (((t - it.start) * fps) + 1e-6).floor() / fps
            }
            None => t,
        };
        if let Some(e) = it.fx.iter().find(|e| e.on && matches!(e.kind.as_str(), "forcemblur" | "widetime" | "timedifference")) {
            return self.render_time_fx(it, t, ex, e);
        }
        if let Some(e) = it.fx.iter().find(|e| e.on && matches!(e.kind.as_str(), "timewarp" | "timedisplacement")) {
            return self.render_time_more(it, t, ex, e);
        }
        if let Some(e) = it.fx.iter().find(|e| e.on && e.kind == "echo") {
            return self.render_echo(it, t, ex, e);
        }
        self.render_item_motion(it, t, ex)
    }

    /// Timewarp (the layer's clock at another speed, frames blended) and Time
    /// Displacement (every pixel from another moment, picked by a map's brightness).
    fn render_time_more(&self, it: &Item, t: f64, ex: &Extra, e: &Effect) -> Result<Option<(LayerBuf, f32, String)>> {
        let def = schema::effect(&e.kind).ok_or_else(|| anyhow!("no {}", e.kind))?;
        let tl = t - it.start;
        let x = self.ectx(it, None);
        let ev = Ev::new(tl, &x, self.vc(), &[def.params]);
        let p = &e.props;
        let fps = self.comp.fps.max(1.0);
        let inside = |tk: f64| tk >= it.start - 1e-9 && tk < it.end();
        if e.kind == "timewarp" {
            let sp = ev.num(p, "speed") / 100.0;
            let src = it.start + tl * sp;
            let blend = ev.str(p, "method") != "frames";
            let f = src * fps;
            let (fa, fb) = (f.floor(), f.floor() + 1.0);
            let k = (f - fa) as f32;
            let ta = (fa / fps).max(it.start);
            if !inside(ta) {
                return Ok(None);
            }
            let a = self.render_item_motion(it, ta, ex)?;
            if !blend || k < 0.02 || !inside(fb / fps) {
                return Ok(a);
            }
            let b = self.render_item_motion(it, fb / fps, ex)?;
            return Ok(match (a, b) {
                (Some((la, op, bl)), Some((lb, _, _))) => Some((mix_bufs(&la, &lb, k), op, bl)),
                (a, _) => a,
            });
        }
        // Time Displacement
        let max = ev.num(p, "max");
        let levels = (ev.num(p, "levels").round() as i32).clamp(1, 12);
        let cur = self.render_item_motion(it, t, ex)?;
        let Some((base, op, bl)) = cur else { return Ok(None) };
        let map_id = ev.str(p, "map");
        let map = if map_id.trim().is_empty() { None } else { self.find_item(map_id.trim()).or_else(|| self.comp.items().find(|i| i.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(map_id.trim())))).and_then(|m| self.render_item_at(m, t, &Extra::none()).ok().flatten()).map(|r| r.0) };
        let mut samples: Vec<(f32, LayerBuf)> = vec![];
        for k in -levels..=levels {
            if k == 0 {
                continue;
            }
            let dt = max * k as f64 / levels as f64;
            let tk = ((t + dt) * fps).round() / fps;
            if inside(tk) {
                if let Some((lb, _, _)) = self.render_item_motion(it, tk, ex)? {
                    samples.push((k as f32 / levels as f32, lb));
                }
            }
        }
        let r = samples.iter().fold(base.rect(), |acc, (_, b)| acc.union(&b.rect()));
        let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
        let get = |lb: &LayerBuf, gx: i32, gy: i32| -> [u8; 4] {
            let (lx, ly) = (gx - lb.x, gy - lb.y);
            if lx < 0 || ly < 0 || lx >= lb.w() as i32 || ly >= lb.h() as i32 {
                return [0; 4];
            }
            let i = ((ly * lb.w() as i32 + lx) * 4) as usize;
            let d = lb.pm.get().data();
            [d[i], d[i + 1], d[i + 2], d[i + 3]]
        };
        let ow = out.w() as usize;
        out.pm.make_mut().data_mut().par_chunks_mut(ow * 4).enumerate().for_each(|(y, row)| {
            let gy = y as i32 + r.y;
            for x in 0..ow {
                let gx = x as i32 + r.x;
                let m = get(map.as_ref().unwrap_or(&base), gx, gy);
                let a = m[3] as f32;
                let v = if a > 0.0 { (0.299 * m[0] as f32 + 0.587 * m[1] as f32 + 0.114 * m[2] as f32) / a } else { 0.5 };
                let want = v * 2.0 - 1.0;
                let pick = samples.iter().map(|(o, b)| (*o, b)).chain(std::iter::once((0.0f32, &base))).min_by(|a, b| (a.0 - want).abs().partial_cmp(&(b.0 - want).abs()).unwrap()).map(|(_, b)| b).unwrap();
                row[x * 4..x * 4 + 4].copy_from_slice(&get(pick, gx, gy));
            }
        });
        Ok(Some((out, op, bl)))
    }

    /// Time effects that sample the layer at other times: Force Motion Blur and
    /// Wide Time average them; Time Difference compares two moments.
    fn render_time_fx(&self, it: &Item, t: f64, ex: &Extra, e: &Effect) -> Result<Option<(LayerBuf, f32, String)>> {
        let g = |k: &str, d: f64| e.props.get(k).map(|a| a.v.num()).unwrap_or(d);
        let fps = self.comp.fps.max(1.0);
        let inside = |tk: f64| tk >= it.start - 1e-9 && tk < it.end();
        if e.kind == "timedifference" {
            let cur = self.render_item_motion(it, t, ex)?;
            let other_t = t + g("offset", -0.0333);
            let other = if inside(other_t) { self.render_item_motion(it, other_t, ex)? } else { None };
            let Some((a, op, blend)) = cur else { return Ok(None) };
            let contrast = g("contrast", 1.0) as f32;
            let absolute = e.props.get("absolute").is_none_or(|v| v.v.bool());
            let r = match &other {
                Some((b, _, _)) => a.rect().union(&b.rect()),
                None => a.rect(),
            };
            let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
            let get = |lb: &LayerBuf, x: i32, y: i32| -> [f32; 4] {
                let (lx, ly) = (x - lb.x, y - lb.y);
                if lx < 0 || ly < 0 || lx >= lb.w() as i32 || ly >= lb.h() as i32 {
                    return [0.0; 4];
                }
                let i = ((ly * lb.w() as i32 + lx) * 4) as usize;
                let d = lb.pm.get().data();
                [d[i] as f32, d[i + 1] as f32, d[i + 2] as f32, d[i + 3] as f32]
            };
            let ow = out.w() as i32;
            let data = out.pm.make_mut().data_mut();
            for y in 0..r.h {
                for x in 0..r.w {
                    let (gx, gy) = (x + r.x, y + r.y);
                    let pa = get(&a, gx, gy);
                    let pb = other.as_ref().map(|(b, _, _)| get(b, gx, gy)).unwrap_or([0.0; 4]);
                    let alpha = pa[3].max(pb[3]);
                    let i = ((y * ow + x) * 4) as usize;
                    for c in 0..3 {
                        let d = (pa[c] - pb[c]) * contrast;
                        let v = if absolute { d.abs() } else { 127.5 + d * 0.5 };
                        data[i + c] = v.clamp(0.0, alpha) as u8;
                    }
                    data[i + 3] = alpha as u8;
                }
            }
            return Ok(Some((out, op, blend)));
        }
        let times: Vec<f64> = if e.kind == "forcemblur" {
            let n = g("samples", 8.0).round().clamp(2.0, 32.0) as i32;
            let span = g("shutter", 180.0) / 360.0 / fps;
            (0..n).map(|k| t + (k as f64 / (n - 1) as f64 - 0.5) * span).collect()
        } else {
            let (f, b) = (g("forward", 3.0).round().clamp(0.0, 30.0) as i32, g("backward", 3.0).round().clamp(0.0, 30.0) as i32);
            (-b..=f).map(|k| t + k as f64 / fps).collect()
        };
        let mut bufs = vec![];
        let mut meta = None;
        for tk in times.into_iter().filter(|tk| inside(*tk)) {
            if let Some((lb, op, bl)) = self.render_item_motion(it, tk, ex)? {
                meta = Some((op, bl));
                bufs.push(lb);
            }
        }
        let Some((op, bl)) = meta else { return Ok(None) };
        let r = bufs.iter().fold(IRect { x: 0, y: 0, w: 0, h: 0 }, |acc, b| acc.union(&b.rect()));
        let mut acc = vec![0u32; (r.w * r.h * 4) as usize];
        for b in &bufs {
            let d = b.pm.get().data();
            let bw = b.w() as i32;
            for y in 0..b.h() as i32 {
                let oy = y + b.y - r.y;
                for x in 0..bw {
                    let ox = x + b.x - r.x;
                    let si = ((y * bw + x) * 4) as usize;
                    let di = ((oy * r.w + ox) * 4) as usize;
                    for c in 0..4 {
                        acc[di + c] += d[si + c] as u32;
                    }
                }
            }
        }
        let nb = bufs.len() as u32;
        let data: Vec<u8> = acc.iter().map(|v| (v / nb) as u8).collect();
        Ok(Some((LayerBuf { pm: Pm::Owned(pixel::pixmap_from_vec(data, r.w as u32, r.h as u32)), x: r.x, y: r.y }, op, bl)))
    }

    fn render_echo(&self, it: &Item, t: f64, ex: &Extra, e: &Effect) -> Result<Option<(LayerBuf, f32, String)>> {
        let g = |k: &str, d: f64| e.props.get(k).map(|a| a.v.num()).unwrap_or(d);
        let (dt, n, decay) = (g("time", 0.05), g("count", 4.0).round().clamp(1.0, 16.0) as i32, g("decay", 0.6).clamp(0.0, 1.0) as f32);
        let mode = e.props.get("mode").map(|a| a.v.str()).unwrap_or_else(|| "behind".into());
        let cur = self.render_item_motion(it, t, ex)?;
        let blend = cur.as_ref().map(|c| c.2.clone()).unwrap_or_else(|| it.props.get("blend").map(|a| a.v.str()).unwrap_or_else(|| "normal".into()));
        let mut echoes = vec![];
        for k in 1..=n {
            let tk = t - dt * k as f64;
            if tk < it.start - 1e-9 || tk >= it.end() {
                continue;
            }
            if let Some((lb, op, _)) = self.render_item_motion(it, tk, ex)? {
                echoes.push((lb, op * decay.powi(k)));
            }
        }
        if echoes.is_empty() {
            return Ok(cur);
        }
        let mut all: Vec<(LayerBuf, f32)> = echoes;
        let echo_mode = match mode.as_str() {
            "add" => "add",
            "screen" => "screen",
            _ => "normal",
        };
        if mode == "front" {
            if let Some((lb, op, _)) = cur {
                all.insert(0, (lb, op));
            }
        } else {
            all.reverse();
            if let Some((lb, op, _)) = cur {
                all.push((lb, op));
            }
        }
        let r = all.iter().fold(IRect { x: 0, y: 0, w: 0, h: 0 }, |acc, (b, _)| acc.union(&b.rect()));
        let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
        for (i, (b, op)) in all.iter().enumerate() {
            let shifted = LayerBuf { pm: Pm::Shared(std::sync::Arc::new(b.pm.get().clone())), x: b.x - r.x, y: b.y - r.y };
            composite(out.pm.make_mut(), &shifted, *op, if i == 0 { "normal" } else { echo_mode });
        }
        Ok(Some((out, 1.0, blend)))
    }

    fn render_item_motion(&self, it: &Item, t: f64, ex: &Extra) -> Result<Option<(LayerBuf, f32, String)>> {
        let mblur = it.props.get("mblur").map(|a| a.v.bool()).unwrap_or(false);
        if mblur && ["pos", "scale", "rot", "rx", "ry"].iter().any(|k| it.props.get(*k).map(|a| a.is_animated()).unwrap_or(false)) {
            return self.render_mblur(it, t, ex);
        }
        self.render_item_at(it, t, ex)
    }

    fn render_mblur(&self, it: &Item, t: f64, ex: &Extra) -> Result<Option<(LayerBuf, f32, String)>> {
        let n = if self.rc.draft { 4 } else { 8 };
        let span = self.comp.shutter / 360.0 / self.comp.fps;
        let mut bufs = vec![];
        let mut meta = None;
        for k in 0..n {
            let dt = (k as f64 / (n - 1) as f64 - 0.5) * span;
            if let Some((lb, op, bl)) = self.render_item_at(it, t + dt, ex)? {
                meta = Some((op, bl));
                bufs.push(lb);
            }
        }
        let Some((op, bl)) = meta else { return Ok(None) };
        let r = bufs.iter().fold(IRect { x: 0, y: 0, w: 0, h: 0 }, |acc, b| acc.union(&b.rect()));
        let mut acc = vec![0u32; (r.w * r.h * 4) as usize];
        for b in &bufs {
            let d = b.pm.get().data();
            let bw = b.w() as i32;
            for y in 0..b.h() as i32 {
                let oy = y + b.y - r.y;
                for x in 0..bw {
                    let ox = x + b.x - r.x;
                    let si = ((y * bw + x) * 4) as usize;
                    let di = ((oy * r.w + ox) * 4) as usize;
                    for c in 0..4 {
                        acc[di + c] += d[si + c] as u32;
                    }
                }
            }
        }
        let nb = bufs.len() as u32;
        let data: Vec<u8> = acc.iter().map(|v| (v / nb) as u8).collect();
        Ok(Some((LayerBuf { pm: Pm::Owned(pixel::pixmap_from_vec(data, r.w as u32, r.h as u32)), x: r.x, y: r.y }, op, bl)))
    }

    fn render_item_at(&self, it: &Item, t: f64, ex: &Extra) -> Result<Option<(LayerBuf, f32, String)>> {
        let tl = t - it.start;
        let lists = Self::lists(it.kind);
        let x0 = self.ectx(it, None);
        let ev0 = Ev::new(tl, &x0, self.vc(), &lists);
        let Some(b) = self.bounds(it, &ev0, &x0, tl) else { return Ok(None) };
        let x = self.ectx(it, Some(b));
        let ev = Ev::new(tl, &x, self.vc(), &lists);
        let w = self.world(it, t, &ev, b);
        let opacity = w.opacity * ex.opacity;
        if opacity <= 0.001 {
            return Ok(None);
        }
        let blend = ev.str(&it.props, "blend");
        let scale = self.sx.max(self.sy);
        let out_t = self.out_t();
        let fxm = self.fx_margin(it, &ev, scale);
        let clip = self.out_rect().pad(fxm.max(0) + 2);
        let mut pre_blurred = false;
        let cam = self.g().camera(t);
        // a 3D layer (3d=1) goes through the 3D path with a camera, or with lights to light it (the default camera then)
        // a 3D layer's plane, camera and comp -> output transform, for lights and depth of field
        let mut lit: Option<(Plane, Cam, Transform)> = None;
        let mut lb = if let Some(cp) = Self::cornerpin(it) {
            let pev = ev.with_lists(&[schema::effect("cornerpin").unwrap().params]);
            let q: Vec<(f64, f64)> = ["tl", "tr", "br", "bl"]
                .iter()
                .map(|k| {
                    let (px, py) = pev.vec(&cp.props, k);
                    let mut pt = Point::from_xy(px as f32, py as f32);
                    out_t.pre_concat(ex.mat).map_point(&mut pt);
                    (pt.x as f64, pt.y as f64)
                })
                .collect();
            let k = (Self::max_scale(&out_t) * 1.5).min(4.0);
            match self.flat(it, &ev, &x, tl, b, k)? {
                Some(src) => warp::warp_to_quad(&src, [q[0], q[1], q[2], q[3]], clip),
                None => None,
            }
        } else if self.has_3d(it, &w, ex, cam.is_some() || self.scene.lock().is_some()) {
            let post = out_t.pre_concat(ex.mat);
            let cam = cam.unwrap_or_else(|| Cam::default_for(self.comp.w as f64, self.comp.h as f64));
            let plane = self.g().world_plane(it, t, &w, b, (ex.rx, ex.ry), Some(&cam));
            // a layer crossing the camera plane is not drawn (After Effects clips it)
            let Some(q) = project_quad(&cam, post, &plane.c) else { return Ok(None) };
            let edge = |a: (f64, f64), c: (f64, f64)| ((a.0 - c.0).powi(2) + (a.1 - c.1).powi(2)).sqrt();
            let kx = edge(q[0], q[1]).max(edge(q[3], q[2])) / b.w.max(1.0) as f64;
            let ky = edge(q[0], q[3]).max(edge(q[1], q[2])) / b.h.max(1.0) as f64;
            let k = ((kx.max(ky) * 1.2) as f32).clamp(0.05, 4.0);
            let src = self.flat(it, &ev, &x, tl, b, k)?;
            let mut out = match &src {
                Some(s) => warp::warp_to_quad(s, q, clip),
                None => None,
            };
            let depth_px = ev.num(&it.props, "extrude");
            if depth_px > 0.01 && matches!(it.kind, ItemKind::Text | ItemKind::Shape | ItemKind::Solid) {
                if let Some(s) = &src {
                    out = self.extruded(it, &ev, s, &plane, depth_px, &cam, post, clip, out);
                }
            }
            lit = Some((plane, cam, post));
            out
        } else if it.kind == ItemKind::Comp && ev.bool(&it.props, "collapse") && self.depth <= 16 {
            // Collapse Transformations: the precomp's layers rasterized straight into this
            // frame through the layer's transform (sharp at any scale, not cropped to its frame)
            match it.src.as_deref().and_then(|s| self.rc.p.comp(s)) {
                Some(c) => {
                    let base = out_t.pre_concat(ex.mat).pre_concat(w.m);
                    let ct = self.nested_time(it, c, tl, &ev);
                    let owned = self.exposed_comp(c, it, &ev);
                    let c = owned.as_ref().unwrap_or(c);
                    let child = self.collapsed_child(it, c, base);
                    let mut pm = Pixmap::new(self.ow.max(1) as u32, self.oh.max(1) as u32).ok_or_else(|| anyhow!("bad output size"))?;
                    child.render_layers(ct, &mut pm)?;
                    pixel::tighten(LayerBuf { pm: Pm::Owned(pm), x: 0, y: 0 }, fxm.max(0) + 2, clip)
                }
                None => None,
            }
        } else {
            let m_out = out_t.pre_concat(ex.mat).pre_concat(w.m);
            self.render_2d(it, &ev, &x, tl, b, m_out, clip, scale, &mut pre_blurred)?
        };
        let Some(lbuf) = lb.as_mut() else { return Ok(None) };
        if let Some(pr) = self.rc.probe.filter(|pr| pr.item == it.id) {
            capture_probe(pr, it, lbuf, &ev, b, out_t.pre_concat(ex.mat).pre_concat(w.m), scale);
        }
        // masks & crop (mask paths live in layer px, transformed like the content)
        if !it.masks.is_empty() || it.fx.iter().any(|e| e.kind == "crop" && e.on) {
            let m_out = out_t.pre_concat(ex.mat).pre_concat(w.m);
            masks::apply_masks(lbuf, &it.masks, &it.fx, &ev, b, m_out, scale);
        }
        // native effects
        if fx_enabled(it) && (it.fx.iter().any(|e| e.on) || it.grade.is_some() || it.pregrade.is_some()) {
            let env = LayerEnv { cr: self, t, me: &it.id };
            let fcx = FxCtx { ev: &ev, scale, out_w: self.ow, out_h: self.oh, frame: (t * self.comp.fps).round() as i64, seed: x.seed, env: Some(&env) };
            let m_out = out_t.pre_concat(ex.mat).pre_concat(w.m);
            // a leading blur may already have been applied at source resolution
            let pre = self.pre_grade(it);
            let own: Vec<&Effect> = it.fx.iter().filter(|e| e.on).skip(pre_blurred as usize).filter(|e| !matches!(e.kind.as_str(), "crop" | "cornerpin" | "posterizetime" | "echo" | "warpstab" | "forcemblur" | "widetime" | "timedifference" | "timewarp" | "timedisplacement")).collect();
            let shared = self.shared_grade(it);
            apply_fx_list(&[&pre[..], &own[..], &shared[..]], lbuf, &fcx, &it.masks, b, m_out, scale);
        }
        // track matte
        if let Some(mt) = &it.matte {
            if let Some(src) = self.find_item(&mt.src) {
                let ms = self.render_item_at(src, t, &Extra::none())?;
                apply_matte(lbuf, ms.as_ref().map(|(b, o, _)| (b, *o)), mt.mode);
            }
        }
        // 3D: lights (After Effects lights 3D layers after their effects), then depth of field
        if let Some((plane, cam3, post)) = lit {
            if let Some(to_comp) = post.invert() {
                let pp = &it.props;
                if ev.bool(pp, "acceptLights") {
                    if let Some(scene) = self.scene.lock().clone() {
                        let mat = light3d::Material {
                            ambient: ev.f(pp, "ambient") / 100.0,
                            diffuse: ev.f(pp, "diffuse") / 100.0,
                            specular: ev.f(pp, "specular") / 100.0,
                            shininess: ev.f(pp, "shininess"),
                            metal: ev.f(pp, "metal") / 100.0,
                            accept_shadows: ev.bool(pp, "acceptShadows"),
                        };
                        light3d::shade(lbuf, &plane, &cam3, to_comp, &mat, &scene, &it.id);
                    }
                }
                if cam3.dof.is_some() {
                    light3d::defocus(lbuf, &plane, &cam3, to_comp, scale, self.out_rect());
                }
            }
            // casts shadows only: the shadow without the layer
            if ev.str(&it.props, "castShadows") == "only" {
                return Ok(None);
            }
        }
        Ok(lb.map(|l| (l, opacity, blend)))
    }

    /// Extrusion (the depth After Effects' Advanced 3D renderer gives text and
    /// shapes): the layer's silhouette in the side color, stacked along its
    /// normal behind the front face, darker toward the back.
    #[allow(clippy::too_many_arguments)]
    fn extruded(&self, it: &Item, ev: &Ev, src: &Pixmap, plane: &Plane, depth_px: f64, cam: &Cam, post: Transform, clip: IRect, front: Option<LayerBuf>) -> Option<LayerBuf> {
        let n = plane.normal();
        let side = {
            let c = ev.color(&it.props, "extrudeColor");
            if c.a > 0.0 {
                [c.r, c.g, c.b]
            } else {
                // a darker shade of the layer's own color
                let (mut s, mut wsum) = ([0.0f64; 3], 0.0f64);
                for px in src.data().chunks_exact(4).step_by(7) {
                    let a = px[3] as f64;
                    if a > 8.0 {
                        for k in 0..3 {
                            s[k] += px[k] as f64;
                        }
                        wsum += a;
                    }
                }
                let m = if wsum > 0.0 { [s[0] / wsum, s[1] / wsum, s[2] / wsum] } else { [0.6; 3] };
                [(m[0] * 0.55) as f32, (m[1] * 0.55) as f32, (m[2] * 0.55) as f32]
            }
        };
        let steps = ((depth_px * self.sx.max(self.sy) as f64 / 1.5).ceil() as usize).clamp(2, 64);
        let mut tex = pixel::new_pixmap(src.width(), src.height());
        tex.data_mut().par_chunks_mut(4).zip(src.data().par_chunks(4)).for_each(|(d, s)| {
            let a = s[3] as f32 / 255.0;
            d[0] = (side[0] * a * 255.0 + 0.5) as u8;
            d[1] = (side[1] * a * 255.0 + 0.5) as u8;
            d[2] = (side[2] * a * 255.0 + 0.5) as u8;
            d[3] = s[3];
        });
        let mut quads = vec![];
        for i in 1..=steps {
            let off = light3d::scale(n, depth_px * i as f64 / steps as f64);
            let pts = plane.c.map(|c| light3d::add(c, off));
            match project_quad(cam, post, &pts) {
                Some(q) => quads.push((i, q)),
                None => return front,
            }
        }
        // seen from the front the back slices go first; seen from behind, the front face does
        let from_front = light3d::dot(n, light3d::sub(cam.pos, plane.center())) < 0.0;
        if from_front {
            quads.reverse();
        }
        let mut r = front.as_ref().map(|f| f.rect()).unwrap_or(IRect { x: 0, y: 0, w: 0, h: 0 });
        for (_, q) in &quads {
            r = r.union(&IRect::bound(&q.iter().map(|p| (p.0 as f32, p.1 as f32)).collect::<Vec<_>>()));
        }
        let r = r.intersect(&clip);
        if r.is_empty() {
            return front;
        }
        let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32)?;
        let draw = |out: &mut LayerBuf, l: LayerBuf| {
            let shifted = LayerBuf { pm: l.pm, x: l.x - r.x, y: l.y - r.y };
            composite(out.pm.make_mut(), &shifted, 1.0, "normal");
        };
        let mut front = front;
        if !from_front {
            if let Some(f) = front.take() {
                draw(&mut out, f);
            }
        }
        for (i, q) in quads {
            if let Some(mut sl) = warp::warp_to_quad(&tex, q, clip) {
                let shade = 1.0 - 0.38 * i as f32 / steps as f32;
                for px in sl.pm.make_mut().data_mut().chunks_exact_mut(4) {
                    for c in &mut px[..3] {
                        *c = (*c as f32 * shade) as u8;
                    }
                }
                draw(&mut out, sl);
            }
        }
        if from_front {
            if let Some(f) = front {
                draw(&mut out, f);
            }
        }
        Some(out)
    }

    /// Renders content flat in layer space at `k` px per layer px (for warps).
    fn flat(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64, b: LBounds, k: f32) -> Result<Option<Pixmap>> {
        let k = k.clamp(0.02, 8.0);
        if Self::is_raster(it) {
            let fs = self.fit_scale(it, ev, &b);
            let need = k * fs.0.max(fs.1) as f32;
            let Some(src) = self.raster(it, tl, ev, need, true)? else { return Ok(None) };
            return Ok(Some((*src).clone()));
        }
        let (w, h) = (((b.w * k).ceil() as u32).clamp(1, 8192), ((b.h * k).ceil() as u32).clamp(1, 8192));
        let mut pm = pixel::new_pixmap(w, h);
        let m = Transform::from_scale(w as f32 / b.w, h as f32 / b.h).pre_translate(-b.x, -b.y);
        self.draw_vector(it, ev, x, tl, &mut pm, m, k);
        Ok(Some(pm))
    }

    /// `fit=blur`: the frame fitted over a blurred, dimmed copy of itself that
    /// fills the comp (portrait footage in landscape and vice versa).
    fn blur_fill(&self, src: &Pixmap, m: Transform, clip: IRect) -> Option<LayerBuf> {
        let r = self.out_rect().intersect(&clip);
        if r.is_empty() {
            return None;
        }
        let (ow, oh) = (self.ow.max(1) as f32, self.oh.max(1) as f32);
        let (dw, dh) = (src.width() as f32, src.height() as f32);
        // background: fill-scaled into a small buffer, blurred there, dimmed
        let sw = 192u32;
        let sh = ((sw as f32 * oh / ow).round() as u32).max(1);
        let mut small = pixel::new_pixmap(sw, sh);
        let k = (sw as f32 / dw).max(sh as f32 / dh);
        pixel::draw_affine(&mut small, src, Transform::from_translate(sw as f32 / 2.0, sh as f32 / 2.0).pre_scale(k, k).pre_translate(-dw / 2.0, -dh / 2.0), false);
        pixel::blur_pixmap(&mut small, sw as f32 / 48.0, 0);
        for px in small.data_mut().chunks_exact_mut(4) {
            for c in &mut px[..3] {
                *c = (*c as u16 * 150 / 256) as u8;
            }
        }
        let mut lb = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32)?;
        let to_lb = Transform::from_translate(-r.x as f32, -r.y as f32);
        let pm = lb.pm.make_mut();
        pixel::draw_affine(pm, &small, to_lb.pre_scale(ow / sw as f32, oh / sh as f32), false);
        let mut fg = pixel::new_pixmap(r.w as u32, r.h as u32);
        pixel::draw_affine(&mut fg, src, to_lb.pre_concat(m), Self::max_scale(&m) > 1.3 && !self.rc.draft);
        pm.draw_pixmap(0, 0, fg.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        Some(lb)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_2d(&self, it: &Item, ev: &Ev, x: &ExprCtx, tl: f64, b: LBounds, m_out: Transform, clip: IRect, scale: f32, pre_blurred: &mut bool) -> Result<Option<LayerBuf>> {
        let fxm = self.fx_margin(it, ev, scale);
        if Self::is_raster(it) {
            let reduce = effects::blur_source_scale(&it.fx, ev, scale);
            let need = Self::max_scale(&m_out) * reduce;
            let Some(mut src) = self.raster(it, tl, ev, need, self.zooming(it))? else { return Ok(None) };
            let (dw, dh) = (src.width() as f32, src.height() as f32);
            // decoded px -> output px
            let m = m_out.pre_scale(b.w / dw, b.h / dh);
            if reduce < 1.0 {
                // Strong leading blur (e.g. blurred background fill): blur the small
                // source instead of the full-size layer, then upscale bilinearly.
                // Edge-clamped, so fills don't darken toward the frame edges.
                let e = it.fx.iter().find(|e| e.on).expect("blur_source_scale saw a blur");
                let pev = ev.with_lists(&[schema::effect("blur").unwrap().params]);
                let sigma = pev.f(&e.props, "radius") * scale / 2.0 / Self::max_scale(&m).max(1e-3);
                let mut pm = (*src).clone();
                pixel::blur_pixmap(&mut pm, sigma, 0);
                src = std::sync::Arc::new(pm);
                *pre_blurred = true;
            }
            if it.kind == ItemKind::Clip && ev.str(&it.props, "fit") == "blur" {
                return Ok(self.blur_fill(&src, m, clip));
            }
            let mut pts = [Point::from_xy(0.0, 0.0), Point::from_xy(dw, 0.0), Point::from_xy(dw, dh), Point::from_xy(0.0, dh)];
            m.map_points(&mut pts);
            let r = IRect::bound(&pts.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>());
            if r.intersect(&self.out_rect()).is_empty() {
                return Ok(None);
            }
            // fast path: integer translation, no resampling
            let is_ident = (m.sx - 1.0).abs() < 1e-4 && (m.sy - 1.0).abs() < 1e-4 && m.kx.abs() < 1e-5 && m.ky.abs() < 1e-5 && (m.tx - m.tx.round()).abs() < 1e-3 && (m.ty - m.ty.round()).abs() < 1e-3;
            if is_ident {
                let mut lb = LayerBuf { pm: Pm::Shared(src.clone()), x: m.tx.round() as i32, y: m.ty.round() as i32 };
                if fxm > 0 {
                    let rr = lb.rect().pad(fxm).intersect(&clip);
                    lb.expand_to(rr.union(&lb.rect().intersect(&clip)));
                }
                return Ok(Some(lb));
            }
            let r = r.pad(fxm).intersect(&clip);
            if r.is_empty() {
                return Ok(None);
            }
            let mut lb = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
            let pm = lb.pm.make_mut();
            let up = Self::max_scale(&m) > 1.3;
            pixel::draw_affine(pm, &src, Transform::from_translate(-r.x as f32, -r.y as f32).pre_concat(m), up && !self.rc.draft && !*pre_blurred);
            return Ok(Some(lb));
        }
        // vector content
        let vm = self.vector_margin(it, ev);
        let mut pts = [
            Point::from_xy(b.x - vm, b.y - vm),
            Point::from_xy(b.x + b.w + vm, b.y - vm),
            Point::from_xy(b.x + b.w + vm, b.y + b.h + vm),
            Point::from_xy(b.x - vm, b.y + b.h + vm),
        ];
        m_out.map_points(&mut pts);
        let r = IRect::bound(&pts.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()).pad(fxm).intersect(&clip);
        if r.is_empty() {
            return Ok(None);
        }
        let mut lb = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
        let m = Transform::from_translate(-r.x as f32, -r.y as f32).pre_concat(m_out);
        self.draw_vector(it, ev, x, tl, lb.pm.make_mut(), m, Self::max_scale(&m_out));
        Ok(Some(lb))
    }

    // ------------------------------------------------------------ transitions

    fn tr_ease(tr: &Transition, default: Ease) -> Ease {
        tr.props.get("ease").and_then(|v| Ease::parse(&v.str()).ok()).unwrap_or(default)
    }

    fn render_side(&self, it: Option<&Item>, t: f64, ex: Extra) -> Result<Option<LayerBuf>> {
        let Some(it) = it else { return Ok(None) };
        Ok(self.render_item(it, t, &ex)?.map(|(mut lb, op, _)| {
            bake_opacity(&mut lb, op);
            lb
        }))
    }

    /// Cube spin as two perspective faces that always fill the frame (a real
    /// camera can't see both faces of a frame-filling cube), meeting at an edge
    /// that sweeps across, with a slight pull-back at the middle.
    fn render_cube(&self, a: Option<&Item>, b: Option<&Item>, q: f64, dir: &str, t: f64) -> Result<Option<LayerBuf>> {
        let full = self.out_rect();
        let side = |it: Option<&Item>| -> Result<Option<Pixmap>> {
            Ok(self.render_side(it, t, Extra::none())?.map(|mut lb| {
                lb.expand_to(full);
                lb.pm.get().clone()
            }))
        };
        let (sa, sb) = (side(a)?, side(b)?);
        let (w, h) = (self.ow as f64, self.oh as f64);
        let s = (q * std::f64::consts::PI).sin();
        let (bulge, far_a, far_b) = (0.06 * s, 0.18 * q, 0.18 * (1.0 - q));
        let back = 1.0 - 0.08 * s;
        let vert = matches!(dir, "up" | "down");
        // A leaves toward `dir`; quads are (along, across) corner lists TL TR BR BL in a frame where A exits to the left
        let len = if vert { h } else { w };
        let e = len * (1.0 - q);
        let qa = [(0.0, far_a), (e, -bulge), (e, 1.0 + bulge), (0.0, 1.0 - far_a)];
        let qb = [(e, -bulge), (len, far_b), (len, 1.0 - far_b), (e, 1.0 + bulge)];
        let mirror = matches!(dir, "right" | "down");
        let place = |quad: [(f64, f64); 4]| -> [(f64, f64); 4] {
            let mut out = quad.map(|(along, across)| {
                let along = if mirror { len - along } else { along };
                let (x, y) = if vert { (across * w, along) } else { (along, across * h) };
                (w / 2.0 + (x - w / 2.0) * back, h / 2.0 + (y - h / 2.0) * back)
            });
            if mirror {
                // keep corners in TL TR BR BL order after flipping
                out = if vert { [out[1], out[2], out[3], out[0]] } else { [out[1], out[0], out[3], out[2]] };
            } else if vert {
                out = [out[0], out[3], out[2], out[1]];
            }
            out
        };
        let mut out = LayerBuf::new(0, 0, self.ow as u32, self.oh as u32).ok_or_else(|| anyhow!("alloc"))?;
        for (src, quad) in [(sa, qa), (sb, qb)] {
            if let Some(src) = src {
                if let Some(face) = warp::warp_to_quad(&src, place(quad), full) {
                    src_over(out.pm.make_mut(), face.pm.get(), face.x, face.y, 1.0);
                }
            }
        }
        Ok(Some(out))
    }

    fn render_transition(&self, tr: &Transition, a: Option<&Item>, b: Option<&Item>, p: f64, t: f64) -> Result<Option<LayerBuf>> {
        let (cw, ch) = (self.comp.w as f32, self.comp.h as f32);
        let c = (cw / 2.0, ch / 2.0);
        let kind = tr.kind.as_str();
        let dir = tr.props.get("dir").map(|v| v.str()).unwrap_or_else(|| "left".into());
        let dv = match dir.as_str() {
            "left" => (-1.0f32, 0.0f32),
            "right" => (1.0, 0.0),
            "up" => (0.0, -1.0),
            "down" => (0.0, 1.0),
            "h" => (1.0, 0.0),
            "v" => (0.0, 1.0),
            _ => (-1.0, 0.0),
        };
        let num = |k: &str, d: f64| tr.props.get(k).map(|v| v.num()).unwrap_or(d);
        let linear_kinds = ["dissolve", "dip", "fadeblack", "fadewhite", "flash", "luma"];
        let pe = Self::tr_ease(tr, if linear_kinds.contains(&kind) { Ease::Linear } else { Ease::InOut(Curve::Cubic) }).apply(p) as f32;
        let about = |s: f32, rot: f32| Transform::from_translate(c.0, c.1).pre_rotate(rot).pre_scale(s, s).pre_translate(-c.0, -c.1);
        let mut ea = Extra::none();
        let mut eb = Extra::none();
        let mut over_order_b_first = false;
        let mut combine_lerp = true;
        match kind {
            "slide" => {
                eb.mat = Transform::from_translate(-dv.0 * (1.0 - pe) * cw, -dv.1 * (1.0 - pe) * ch);
                combine_lerp = false;
            }
            "push" | "whip" => {
                ea.mat = Transform::from_translate(dv.0 * pe * cw, dv.1 * pe * ch);
                eb.mat = Transform::from_translate(-dv.0 * (1.0 - pe) * cw, -dv.1 * (1.0 - pe) * ch);
                combine_lerp = false;
            }
            "reveal" => {
                ea.mat = Transform::from_translate(dv.0 * pe * cw, dv.1 * pe * ch);
                over_order_b_first = true;
                combine_lerp = false;
            }
            "zoom" => {
                let amt = num("amount", 1.5) as f32;
                ea.mat = about(1.0 + (amt - 1.0) * pe, 0.0);
                eb.mat = about(1.0 / amt + (1.0 - 1.0 / amt) * pe, 0.0);
            }
            "zoomout" => {
                ea.mat = about((1.0 - pe).max(0.001), 0.0);
                ea.opacity = 1.0 - pe * 0.6;
                over_order_b_first = true;
                combine_lerp = false;
            }
            "spin" => {
                let turns = num("turns", 0.5) as f32 * 360.0;
                ea.mat = about(1.0 - pe * 0.6, pe * turns);
                eb.mat = about(0.4 + 0.6 * pe, -(1.0 - pe) * turns);
            }
            "flip" => {
                let vert = dir == "v";
                if pe < 0.5 {
                    if vert {
                        ea.rx = pe as f64 * 180.0;
                    } else {
                        ea.ry = pe as f64 * 180.0;
                    }
                } else if vert {
                    eb.rx = -(1.0 - pe as f64) * 180.0;
                } else {
                    eb.ry = -(1.0 - pe as f64) * 180.0;
                }
            }
            _ => {}
        }
        let (show_a, show_b) = match kind {
            "flip" => (pe < 0.5, pe >= 0.5),
            "pixelate" | "glitch" => (true, true),
            _ => (true, true),
        };
        if kind == "cube" {
            return self.render_cube(a, b, pe as f64, &dir, t);
        }
        let la = if show_a { self.render_side(a, t, ea)? } else { None };
        let lb = if show_b { self.render_side(b, t, eb)? } else { None };
        if la.is_none() && lb.is_none() && !matches!(kind, "dip" | "fadeblack" | "fadewhite" | "flash") {
            return Ok(None);
        }
        if !combine_lerp {
            let r = la.as_ref().map(|l| l.rect()).unwrap_or(IRect { x: 0, y: 0, w: 0, h: 0 }).union(&lb.as_ref().map(|l| l.rect()).unwrap_or(IRect { x: 0, y: 0, w: 0, h: 0 })).intersect(&self.out_rect());
            if r.is_empty() {
                return Ok(None);
            }
            let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).ok_or_else(|| anyhow!("alloc"))?;
            let order: Vec<&Option<LayerBuf>> = if over_order_b_first { vec![&lb, &la] } else { vec![&la, &lb] };
            for l in order.into_iter().flatten() {
                src_over(out.pm.make_mut(), l.pm.get(), l.x - r.x, l.y - r.y, 1.0);
            }
            if kind == "whip" {
                let amount = ((p * std::f64::consts::PI).sin() as f32) * 0.12 * cw.max(ch) * self.sx;
                blur_pixmap(out.pm.make_mut(), amount / 2.0, if dv.0 != 0.0 { 1 } else { 2 });
            }
            return Ok(Some(out));
        }
        // lerp-based transitions over the union (full frame for dips)
        let full = matches!(kind, "dip" | "fadeblack" | "fadewhite" | "flash" | "luma");
        let mut r = la.as_ref().map(|l| l.rect()).unwrap_or(IRect { x: 0, y: 0, w: 0, h: 0 }).union(&lb.as_ref().map(|l| l.rect()).unwrap_or(IRect { x: 0, y: 0, w: 0, h: 0 }));
        if full {
            r = r.union(&self.out_rect());
        }
        let r = r.intersect(&self.out_rect());
        if r.is_empty() {
            return Ok(None);
        }
        let mut aa = match la {
            Some(mut l) => {
                l.expand_to(r);
                l
            }
            None => LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).unwrap(),
        };
        let mut bb = match lb {
            Some(mut l) => {
                l.expand_to(r);
                l
            }
            None => LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).unwrap(),
        };
        let soft = num("soft", 0.08).max(0.0005) as f32;
        let (ow, oh) = (self.ow as f32, self.oh as f32);
        let (rx0, ry0) = (r.x as f32, r.y as f32);
        let pp = pe;
        let edge = move |u: f32| ((pp * (1.0 + soft) - u) / soft).clamp(0.0, 1.0);
        match kind {
            "dip" | "fadeblack" | "fadewhite" => {
                let col = match kind {
                    "fadeblack" => Color::BLACK,
                    "fadewhite" => Color::WHITE,
                    _ => tr.props.get("color").map(|v| v.color()).unwrap_or(Color::BLACK),
                };
                let cpx = col.to_premul_u8();
                let mut solid = pixel::new_pixmap(r.w as u32, r.h as u32);
                for px in solid.data_mut().chunks_exact_mut(4) {
                    px.copy_from_slice(&cpx);
                }
                if pe < 0.5 {
                    let k = pe * 2.0;
                    lerp_into(aa.pm.make_mut(), &solid, |_, _, _| k);
                    return Ok(Some(aa));
                } else {
                    let k = (pe - 0.5) * 2.0;
                    let mut s2 = solid;
                    lerp_into(&mut s2, bb.pm.get(), |_, _, _| k);
                    return Ok(Some(LayerBuf { pm: Pm::Owned(s2), x: r.x, y: r.y }));
                }
            }
            "dissolve" => lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| pp),
            "wipe" => {
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let (gx, gy) = ((x as f32 + rx0 + 0.5) / ow, (y as f32 + ry0 + 0.5) / oh);
                    let u = match dir.as_str() {
                        "left" => 1.0 - gx,
                        "right" => gx,
                        "up" => 1.0 - gy,
                        _ => gy,
                    };
                    edge(u)
                });
            }
            "iris" | "irisclose" | "diamond" => {
                let close = kind == "irisclose";
                let diamond = kind == "diamond";
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let (dx, dy) = ((x as f32 + rx0 + 0.5) / ow - 0.5, (y as f32 + ry0 + 0.5) / oh - 0.5);
                    let d = if diamond { dx.abs() + dy.abs() } else { (dx * dx * (ow / oh).powi(2) + dy * dy).sqrt() / (0.5 * ((ow / oh).powi(2) + 1.0).sqrt()) };
                    let d = d.clamp(0.0, 1.0);
                    if close {
                        1.0 - (((1.0 - pp) * (1.0 + soft) - d) / soft).clamp(0.0, 1.0)
                    } else {
                        edge(d)
                    }
                });
            }
            "clock" => {
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let (dx, dy) = ((x as f32 + rx0 + 0.5) - ow / 2.0, (y as f32 + ry0 + 0.5) - oh / 2.0);
                    let a = (dx.atan2(-dy) / std::f32::consts::TAU).rem_euclid(1.0);
                    edge(a)
                });
            }
            "barn" => {
                let vert = dir == "v";
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let u = if vert { ((y as f32 + ry0 + 0.5) / oh - 0.5).abs() * 2.0 } else { ((x as f32 + rx0 + 0.5) / ow - 0.5).abs() * 2.0 };
                    edge(u)
                });
            }
            "blinds" => {
                let n = num("count", 10.0).max(1.0) as f32;
                let horiz = dir == "h";
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let g = if horiz { (x as f32 + rx0) / ow } else { (y as f32 + ry0) / oh };
                    edge((g * n).fract())
                });
            }
            "luma" => {
                let inv = tr.props.get("invert").map(|v| v.bool()).unwrap_or(false);
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, bp| {
                    let a = bp[3] as f32;
                    let l = if a > 0.0 { (0.2126 * bp[0] as f32 + 0.7152 * bp[1] as f32 + 0.0722 * bp[2] as f32) / a } else { 0.0 };
                    let u = if inv { 1.0 - l } else { l };
                    edge(1.0 - u)
                });
            }
            "blur" => {
                let amt = num("amount", 40.0) as f32 * self.sx;
                blur_pixmap(aa.pm.make_mut(), amt * (pe * 2.0).min(1.0) / 2.0, 0);
                blur_pixmap(bb.pm.make_mut(), amt * (2.0 - pe * 2.0).min(1.0) / 2.0, 0);
                let k = smoothstep(0.3, 0.7, pe as f64) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| k);
            }
            "pixelate" => {
                let mx = num("size", 60.0);
                let s = (mx * (1.0 - (2.0 * pe as f64 - 1.0).abs())).max(1.0);
                let pix = Effect { id: String::new(), kind: "pixelate".into(), on: true, props: [("size".to_string(), crate::model::anim::Anim::new(Val::N(s)))].into_iter().collect() };
                let x = ExprCtx::default();
                let ev = Ev::new(0.0, &x, self.vc(), &[]);
                let fcx = FxCtx { ev: &ev, scale: self.sx, out_w: self.ow, out_h: self.oh, frame: 0, seed: 0, env: None };
                effects::apply(&pix, &mut aa, &fcx);
                effects::apply(&pix, &mut bb, &fcx);
                let k = smoothstep(0.45, 0.55, pe as f64) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| k);
            }
            "glitch" | "flash" => {
                let k = smoothstep(0.4, 0.6, pe as f64) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| k);
                let peak = 1.0 - (2.0 * pe - 1.0).abs();
                if kind == "glitch" {
                    let g = Effect { id: String::new(), kind: "glitch".into(), on: true, props: [("amount".to_string(), crate::model::anim::Anim::new(Val::N(peak as f64)))].into_iter().collect() };
                    let x = ExprCtx::default();
                    let ev = Ev::new(t, &x, self.vc(), &[]);
                    let fcx = FxCtx { ev: &ev, scale: self.sx, out_w: self.ow, out_h: self.oh, frame: (t * self.comp.fps) as i64, seed: 77, env: None };
                    effects::apply(&g, &mut aa, &fcx);
                } else {
                    let col = tr.props.get("color").map(|v| v.color()).unwrap_or(Color::WHITE);
                    let f = peak.powf(1.5);
                    let cp = [col.r * 255.0, col.g * 255.0, col.b * 255.0];
                    let pm = aa.pm.make_mut();
                    pm.data_mut().par_chunks_mut(4).for_each(|px| {
                        let na = px[3] as f32 + (255.0 - px[3] as f32) * f;
                        for i in 0..3 {
                            px[i] = (px[i] as f32 + cp[i] * f).min(na) as u8;
                        }
                        px[3] = na as u8;
                    });
                }
            }
            "blocks" => {
                let bs = (num("size", 48.0) as f32 * self.sx).max(1.0);
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let r = (effects::hash2(((x as f32 + rx0) / bs) as u32, ((y as f32 + ry0) / bs) as u32, 0x51ed) & 0xffff) as f32 / 65535.0;
                    if r < pp {
                        1.0
                    } else {
                        0.0
                    }
                });
            }
            "checker" => {
                let cs = ow / num("count", 8.0).max(1.0) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let (gx, gy) = ((x as f32 + rx0) / cs, (y as f32 + ry0) / cs);
                    let even = (gx.floor() as i64 + gy.floor() as i64).rem_euclid(2) == 0;
                    let u = gx.fract();
                    if (if even { pp * 2.0 } else { pp * 2.0 - 1.0 }) > u {
                        1.0
                    } else {
                        0.0
                    }
                });
            }
            "inset" | "irisbox" | "iriscross" | "band" => {
                let n = num("count", 8.0).max(1.0) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| {
                    let (gx, gy) = ((x as f32 + rx0 + 0.5) / ow, (y as f32 + ry0 + 0.5) / oh);
                    let (dx, dy) = ((gx - 0.5).abs() * 2.0, (gy - 0.5).abs() * 2.0);
                    let u = match kind {
                        "irisbox" => dx.max(dy),
                        "iriscross" => dx.min(dy),
                        "band" => {
                            let (along, across) = if dir == "v" { (gy, gx) } else { (gx, gy) };
                            if ((across * n).floor() as i64) % 2 == 0 {
                                along
                            } else {
                                1.0 - along
                            }
                        }
                        _ => match dir.as_str() {
                            "tr" => (1.0 - gx).max(gy),
                            "bl" => gx.max(1.0 - gy),
                            "br" => (1.0 - gx).max(1.0 - gy),
                            "center" => dx.max(dy),
                            _ => gx.max(gy),
                        },
                    };
                    edge(u)
                });
            }
            "filmdissolve" | "additive" => {
                let film = kind == "filmdissolve";
                let (ka, kb) = ((2.0 * (1.0 - pp)).min(1.0), (2.0 * pp).min(1.0));
                let lin: Vec<f32> = (0..256).map(|v| (v as f32 / 255.0).powf(2.2)).collect();
                mix_px(aa.pm.make_mut(), bb.pm.get(), |a, b| {
                    let mut o = [0u8; 4];
                    for k in 0..4 {
                        let v = if film && k < 3 {
                            (lin[a[k] as usize] * (1.0 - pp) + lin[b[k] as usize] * pp).powf(1.0 / 2.2) * 255.0
                        } else if film {
                            a[k] as f32 * (1.0 - pp) + b[k] as f32 * pp
                        } else {
                            a[k] as f32 * ka + b[k] as f32 * kb
                        };
                        o[k] = v.round().clamp(0.0, 255.0) as u8;
                    }
                    o[0] = o[0].min(o[3]);
                    o[1] = o[1].min(o[3]);
                    o[2] = o[2].min(o[3]);
                    o
                });
            }
            "leak" => {
                let k = smoothstep(0.35, 0.65, pe as f64) as f32;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| k);
                let peak = 1.0 - (2.0 * pe - 1.0).abs();
                let col = tr.props.get("color").cloned().unwrap_or_else(|| Val::S("#ff7a18".into()));
                let col = crate::model::anim::Anim::new(Val::C(col.color()));
                let leak = Effect { id: String::new(), kind: "lightleak".into(), on: true, props: [("amount".to_string(), crate::model::anim::Anim::new(Val::N(peak as f64 * 0.95))), ("color".to_string(), col)].into_iter().collect() };
                let x = ExprCtx::default();
                let ev = Ev::new(t, &x, self.vc(), &[]);
                let fcx = FxCtx { ev: &ev, scale: self.sx, out_w: self.ow, out_h: self.oh, frame: (t * self.comp.fps) as i64, seed: 11, env: None };
                effects::apply(&leak, &mut aa, &fcx);
            }
            "burn" => {
                let col = tr.props.get("color").map(|v| v.color()).unwrap_or(Color::rgba(1.0, 0.42, 0.0, 1.0));
                let (w, h) = (aa.w() as usize, aa.h() as usize);
                // noise on a coarse grid; the burn front moves through it
                let step = 4usize;
                let (gw, gh) = (w / step + 2, h / step + 2);
                let grid: Vec<f32> = (0..gw * gh)
                    .into_par_iter()
                    .map(|i| super::noise::fbm(((i % gw * step) as f32 + rx0) / ow * 3.0, ((i / gw * step) as f32 + ry0) / ow * 3.0, 0.0, 4.0, super::noise::Kind::Smooth, 77))
                    .collect();
                let noise = move |x: usize, y: usize| {
                    let (fx, fy) = (x as f32 / step as f32, y as f32 / step as f32);
                    let (ix, iy) = ((fx as usize).min(gw - 2), (fy as usize).min(gh - 2));
                    let (tx, ty) = (fx - ix as f32, fy - iy as f32);
                    let g = |a: usize, b: usize| grid[b * gw + a];
                    (g(ix, iy) * (1.0 - tx) + g(ix + 1, iy) * tx) * (1.0 - ty) + (g(ix, iy + 1) * (1.0 - tx) + g(ix + 1, iy + 1) * tx) * ty
                };
                let e = pp * (1.0 + 2.0 * soft) - soft;
                lerp_into(aa.pm.make_mut(), bb.pm.get(), |x, y, _| ((e - noise(x as usize, y as usize)) / soft + 0.5).clamp(0.0, 1.0));
                let glow_k = 1.0 - (2.0 * pp - 1.0).powi(2);
                let cp = [col.r * 255.0, col.g * 255.0, col.b * 255.0];
                aa.pm.make_mut().data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
                    for x in 0..w {
                        let g = (-((noise(x, y) - e) / (soft * 1.5)).powi(2)).exp() * glow_k;
                        if g < 0.01 {
                            continue;
                        }
                        let px = &mut row[x * 4..x * 4 + 4];
                        let na = (px[3] as f32 + (255.0 - px[3] as f32) * g).min(255.0);
                        for i in 0..3 {
                            px[i] = (px[i] as f32 + cp[i] * g).min(na) as u8;
                        }
                        px[3] = na as u8;
                    }
                });
            }
            _ => lerp_into(aa.pm.make_mut(), bb.pm.get(), |_, _, _| pp),
        }
        Ok(Some(aa))
    }

    // ------------------------------------------------------------ frame

    fn units(&self, t: f64) -> Vec<Unit<'a>> {
        let mut out = vec![];
        let matte_src: HashSet<&str> = self.comp.items().filter_map(|i| i.matte.as_ref().map(|m| m.src.as_str())).collect();
        // layer switches: solo (only soloed layers show) and guide layers (previews only)
        let flag = |it: &Item, k: &str| it.props.get(k).is_some_and(|a| a.v.bool());
        let solo_any = self.comp.items().any(|i| !i.off && !i.kind.is_invisible() && flag(i, "solo"));
        let draft = self.rc.draft;
        let hidden = |it: &Item| (solo_any && !flag(it, "solo")) || (!draft && flag(it, "guide"));
        let fd = 0.5 / self.comp.fps.max(1.0);
        for tr in self.comp.vtracks() {
            if tr.hidden {
                continue;
            }
            let items = &tr.items;
            let mut used = vec![false; items.len()];
            for i in 0..items.len().saturating_sub(1) {
                let (a, b) = (&items[i], &items[i + 1]);
                let Some(trn) = &a.tout else { continue };
                if (b.start - a.end()).abs() > fd || a.off || b.off {
                    continue;
                }
                let d = trn.dur.max(1e-3);
                let cut = a.end();
                let (w0, w1) = (cut - d / 2.0, cut + d / 2.0);
                if t >= w0 && t < w1 {
                    out.push(Unit::Pair(a, b, trn, (t - w0) / d));
                    used[i] = true;
                    used[i + 1] = true;
                }
            }
            for (i, it) in items.iter().enumerate() {
                if used[i] || it.off || it.kind.is_invisible() || !it.contains(t) || matte_src.contains(it.id.as_str()) || hidden(it) {
                    continue;
                }
                let prev_adj = i > 0 && items[i - 1].tout.is_some() && (it.start - items[i - 1].end()).abs() <= fd;
                let next_adj = i + 1 < items.len() && (items[i + 1].start - it.end()).abs() <= fd;
                let mut edge = None;
                if let Some(tn) = &it.tin {
                    if !prev_adj && t < it.start + tn.dur {
                        edge = Some((tn, true, ((t - it.start) / tn.dur.max(1e-3)).clamp(0.0, 1.0)));
                    }
                }
                if let Some(tn) = &it.tout {
                    if !next_adj && t >= it.end() - tn.dur {
                        edge = Some((tn, false, ((t - (it.end() - tn.dur)) / tn.dur.max(1e-3)).clamp(0.0, 1.0)));
                    }
                }
                if it.kind == ItemKind::Adjust {
                    let k = match edge {
                        Some((_, true, p)) => p,
                        Some((_, false, p)) => 1.0 - p,
                        None => 1.0,
                    };
                    out.push(Unit::Adjust(it, k));
                } else {
                    out.push(Unit::Single(it, edge));
                }
            }
        }
        out
    }

    fn render_unit(&self, u: &Unit, t: f64) -> Result<Option<(LayerBuf, f32, String)>> {
        match u {
            Unit::Single(it, None) => self.render_item(it, t, &Extra::none()),
            Unit::Single(it, Some((tr, is_in, p))) => {
                let (a, b, prog) = if *is_in { (None, Some(*it), *p) } else { (Some(*it), None, *p) };
                let blend = it.props.get("blend").map(|v| v.v.str()).unwrap_or_else(|| "normal".into());
                Ok(self.render_transition(tr, a, b, prog, t)?.map(|lb| (lb, 1.0, blend)))
            }
            Unit::Pair(a, b, tr, p) => Ok(self.render_transition(tr, Some(*a), Some(*b), *p, t)?.map(|lb| (lb, 1.0, "normal".to_string()))),
            Unit::Adjust(..) => Ok(None),
        }
    }

    /// Compositing order of a group: track order, except that runs of
    /// consecutive 3D layers are sorted back to front through the camera.
    fn stacking_order(&self, group: &[Unit], t: f64) -> Vec<usize> {
        let mut order: Vec<usize> = (0..group.len()).collect();
        if group.len() < 2 {
            return order;
        }
        let g = self.g();
        let active = g.camera(t);
        let cam = active.unwrap_or_else(|| Cam::default_for(self.comp.w as f64, self.comp.h as f64));
        let depth: Vec<Option<f64>> = group
            .iter()
            .map(|u| match u {
                Unit::Single(it, _) => g.depth(it, t, &cam, active.is_some()),
                _ => None,
            })
            .collect();
        let mut i = 0;
        while i < order.len() {
            let mut j = i;
            while j < order.len() && depth[j].is_some() {
                j += 1;
            }
            if j - i > 1 {
                order[i..j].sort_by(|a, b| depth[*b].partial_cmp(&depth[*a]).unwrap_or(std::cmp::Ordering::Equal));
            }
            i = j.max(i + 1);
        }
        order
    }

    /// The effects of the pre-clip group grade `it` is linked to (before its own).
    fn pre_grade(&self, it: &Item) -> Vec<&'a Effect> {
        let p: &'a Project = self.rc.p;
        it.pregrade.as_ref().and_then(|g| p.grades.get(g)).map(|v| v.iter().filter(|e| e.on).collect()).unwrap_or_default()
    }

    /// The effects of the shared grade `it` is linked to (after its own).
    fn shared_grade(&self, it: &Item) -> Vec<&'a Effect> {
        let p: &'a Project = self.rc.p;
        it.grade.as_ref().and_then(|g| p.grades.get(g)).map(|v| v.iter().filter(|e| e.on).collect()).unwrap_or_default()
    }

    fn apply_adjust(&self, it: &Item, k: f64, t: f64, out: &mut Pixmap) {
        let tl = t - it.start;
        let lists = Self::lists(it.kind);
        let b = LBounds { x: 0.0, y: 0.0, w: self.comp.w as f32, h: self.comp.h as f32 };
        let x = self.ectx(it, Some(b));
        let ev = Ev::new(tl, &x, self.vc(), &lists);
        let op = ev.f(&it.props, "opacity") * k as f32;
        if op <= 0.001 || !fx_enabled(it) {
            return;
        }
        let w = self.world(it, t, &ev, b);
        let mut lb = LayerBuf { pm: Pm::Owned(out.clone()), x: 0, y: 0 };
        let scale = self.sx.max(self.sy);
        let env = LayerEnv { cr: self, t, me: &it.id };
        let fcx = FxCtx { ev: &ev, scale, out_w: self.ow, out_h: self.oh, frame: (t * self.comp.fps).round() as i64, seed: x.seed, env: Some(&env) };
        let effect_m = self.out_t().pre_concat(w.m);
        if let Some(pr) = self.rc.probe.filter(|pr| pr.item == it.id) {
            capture_probe(pr, it, &lb, &ev, b, effect_m, scale);
        }
        let pre = self.pre_grade(it);
        let own: Vec<&Effect> = it.fx.iter().filter(|e| e.on).collect();
        let shared = self.shared_grade(it);
        apply_fx_list(&[&pre[..], &own[..], &shared[..]], &mut lb, &fcx, &it.masks, b, effect_m, scale);
        if !it.masks.is_empty() || it.fx.iter().any(|e| e.kind == "crop") {
            masks::apply_masks(&mut lb, &it.masks, &it.fx, &ev, b, self.out_t().pre_concat(w.m), scale);
        }
        let blend = ev.str(&it.props, "blend");
        composite(out, &lb, op, &blend);
    }

    /// Lights at time t, and the 3D layers that cast shadows from them (None without lights).
    fn build_scene(&self, t: f64) -> Option<std::sync::Arc<light3d::Scene>> {
        let g = self.g();
        let active = |i: &&Item| !i.off && i.contains(t);
        let lights: Vec<light3d::Light> = self.comp.vtracks().filter(|tr| !tr.hidden).flat_map(|tr| tr.items.iter()).filter(active).filter(|i| i.kind == ItemKind::Light).map(|it| g.light(it, t)).collect();
        if lights.is_empty() {
            return None;
        }
        let mut casters = vec![];
        if lights.iter().any(|l| l.shadows) {
            let cam = g.camera(t).unwrap_or_else(|| Cam::default_for(self.comp.w as f64, self.comp.h as f64));
            for it in self.comp.vtracks().filter(|tr| !tr.hidden).flat_map(|tr| tr.items.iter()).filter(active) {
                if it.kind.is_invisible() || it.kind == ItemKind::Adjust || it.props.get("castShadows").is_none_or(|a| a.v.str() == "off") {
                    continue;
                }
                let tl = t - it.start;
                let lists = Self::lists(it.kind);
                let x0 = self.ectx(it, None);
                let ev0 = Ev::new(tl, &x0, self.vc(), &lists);
                let Some(b) = self.bounds(it, &ev0, &x0, tl) else { continue };
                let x = self.ectx(it, Some(b));
                let ev = Ev::new(tl, &x, self.vc(), &lists);
                let w = self.world(it, t, &ev, b);
                if !g.is_3d(it, &w, true) {
                    continue;
                }
                let plane = g.world_plane(it, t, &w, b, (0.0, 0.0), Some(&cam));
                let k = (256.0 / b.w.max(b.h).max(1.0)).min(1.0);
                let Ok(Some(tex)) = self.flat(it, &ev, &x, tl, b, k) else { continue };
                casters.push(light3d::Caster::new(it.id.clone(), plane, &tex, ev.f(&it.props, "lightTrans") / 100.0, &lights));
            }
        }
        Some(std::sync::Arc::new(light3d::Scene { lights, casters }))
    }

    fn render(&self, t: f64, out: &mut Pixmap) -> Result<()> {
        let bg = self.comp.bg.to_premul_u8();
        if bg[3] > 0 {
            for px in out.data_mut().chunks_exact_mut(4) {
                px.copy_from_slice(&bg);
            }
        } else {
            out.fill(resvg::tiny_skia::Color::TRANSPARENT);
        }
        self.render_layers(t, out)
    }

    /// Composites the comp's layers over what `out` already holds (its background,
    /// or for a collapsed precomp drawn straight in, the parent's layers below).
    fn render_layers(&self, t: f64, out: &mut Pixmap) -> Result<()> {
        *self.scene.lock() = self.build_scene(t);
        let units = self.units(t);
        // Preserve Underlying Transparency needs the coverage of the layers below (the background excluded)
        let preserve = |u: &Unit| matches!(u, Unit::Single(it, _) if it.props.get("preserve").is_some_and(|a| a.v.bool()));
        let mut cover: Option<Vec<u8>> = units.iter().any(preserve).then(|| vec![0u8; (out.width() * out.height()) as usize]);
        // groups separated by adjustment layers; each group renders in parallel
        let mut start = 0;
        while start < units.len() {
            let end = units[start..].iter().position(|u| matches!(u, Unit::Adjust(..))).map(|p| start + p).unwrap_or(units.len());
            let group = &units[start..end];
            // collapsed precomps drawn straight onto the frame, in stacking order (not as one image)
            let direct: Vec<Option<Transform>> = group
                .iter()
                .map(|u| match u {
                    Unit::Single(it, None) if cover.is_none() => self.direct_collapse(it, t),
                    _ => None,
                })
                .collect();
            let render_one = |(i, u): (usize, &Unit)| if direct[i].is_some() { Ok(None) } else { self.render_unit(u, t) };
            let rendered: Vec<Result<Option<(LayerBuf, f32, String)>>> = if group.len() > 1 { group.par_iter().enumerate().map(render_one).collect() } else { group.iter().enumerate().map(render_one).collect() };
            let mut rendered: Vec<Option<Result<Option<(LayerBuf, f32, String)>>>> = rendered.into_iter().map(Some).collect();
            for i in self.stacking_order(group, t) {
                if let (Some(base), Unit::Single(it, _)) = (direct[i], &group[i]) {
                    rendered[i].take();
                    self.render_collapsed_onto(it, t, base, out)?;
                    continue;
                }
                if let Some((mut lb, op, blend)) = rendered[i].take().unwrap()? {
                    if let Some(cv) = cover.as_mut() {
                        if preserve(&group[i]) {
                            stencil(&mut lb, cv, out.width() as i32, out.height() as i32);
                        } else {
                            add_cover(cv, &lb, op, out.width() as i32, out.height() as i32);
                        }
                    }
                    composite(out, &lb, op, &blend);
                }
            }
            if end < units.len() {
                if let Unit::Adjust(it, k) = &units[end] {
                    self.apply_adjust(it, *k, t, out);
                }
                start = end + 1;
            } else {
                break;
            }
        }
        Ok(())
    }
}

/// A mix of two layer buffers: `a` toward `b` by `k` (0..1), over their union.
fn mix_bufs(a: &LayerBuf, b: &LayerBuf, k: f32) -> LayerBuf {
    let r = a.rect().union(&b.rect());
    let mut out = LayerBuf::new(r.x, r.y, r.w as u32, r.h as u32).unwrap();
    let ow = out.w() as usize;
    let get = |lb: &LayerBuf, gx: i32, gy: i32| -> [f32; 4] {
        let (lx, ly) = (gx - lb.x, gy - lb.y);
        if lx < 0 || ly < 0 || lx >= lb.w() as i32 || ly >= lb.h() as i32 {
            return [0.0; 4];
        }
        let i = ((ly * lb.w() as i32 + lx) * 4) as usize;
        let d = lb.pm.get().data();
        [d[i] as f32, d[i + 1] as f32, d[i + 2] as f32, d[i + 3] as f32]
    };
    out.pm.make_mut().data_mut().par_chunks_mut(ow * 4).enumerate().for_each(|(y, row)| {
        for x in 0..ow {
            let (gx, gy) = (x as i32 + r.x, y as i32 + r.y);
            let (pa, pb) = (get(a, gx, gy), get(b, gx, gy));
            for c in 0..4 {
                row[x * 4 + c] = (pa[c] + (pb[c] - pa[c]) * k).round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}

/// What effects can read of the rest of the comp while one layer renders.
struct LayerEnv<'r, 'a> {
    cr: &'r CompR<'a>,
    t: f64,
    me: &'r str,
}

thread_local! {
    /// How deep effects are reading other layers (a map that reads a map ...).
    static FX_SRC_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl LayerEnv<'_, '_> {
    fn item(&self, key: &str) -> Option<&Item> {
        let k = key.trim();
        self.cr.find_item(k).or_else(|| self.cr.comp.items().find(|i| i.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(k))))
    }
    /// The media and its time now for a layer or media id.
    fn sound(&self, key: &str) -> Option<(&crate::model::project::AudioFeat, f64)> {
        let p = self.cr.rc.p;
        if let Some(f) = p.audio.get(key.trim()) {
            return Some((f, self.t));
        }
        if let Some(it) = self.item(key) {
            let m = it.src.as_deref()?;
            let st = it.src_in + (self.t - it.start) * it.speed();
            return Some((p.audio.get(m)?, st));
        }
        let m = p.media(key)?;
        Some((p.audio.get(&m.id)?, self.t))
    }
}

impl effects::FxEnv for LayerEnv<'_, '_> {
    fn layer(&self, id: &str) -> Option<LayerBuf> {
        let it = self.item(id)?;
        if it.id == self.me || FX_SRC_DEPTH.with(|d| d.get()) >= 3 {
            return None;
        }
        FX_SRC_DEPTH.with(|d| d.set(d.get() + 1));
        let r = self.cr.render_item_at(it, self.t, &Extra::none());
        FX_SRC_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        r.ok().flatten().map(|(lb, op, _)| {
            if op < 0.999 {
                let mut lb = lb;
                for v in lb.pm.make_mut().data_mut().iter_mut() {
                    *v = (*v as f32 * op.clamp(0.0, 1.0)) as u8;
                }
                lb
            } else {
                lb
            }
        })
    }
    fn spectrum(&self, id: &str, avg: f64) -> Option<Vec<f32>> {
        let (f, st) = self.sound(id)?;
        Some(f.spectrum(st, avg))
    }
    fn waveform(&self, id: &str, span: f64, n: usize) -> Option<Vec<(f32, f32)>> {
        let (f, st) = self.sound(id)?;
        Some(f.waveform(st - span / 2.0, span, n))
    }
}

/// Preserve Underlying Transparency: keeps a layer only where the layers below cover the frame.
fn stencil(lb: &mut LayerBuf, cover: &[u8], w: i32, h: i32) {
    let (lx, ly, lw, lh) = (lb.x, lb.y, lb.w() as i32, lb.h() as i32);
    let pm = lb.pm.make_mut();
    pm.data_mut().par_chunks_mut(lw as usize * 4).enumerate().for_each(|(y, row)| {
        let gy = ly + y as i32;
        for x in 0..lw {
            let gx = lx + x;
            let k = if gx < 0 || gy < 0 || gx >= w || gy >= h { 0.0 } else { cover[(gy * w + gx) as usize] as f32 / 255.0 };
            if k < 1.0 {
                for c in &mut row[x as usize * 4..x as usize * 4 + 4] {
                    *c = (*c as f32 * k + 0.5) as u8;
                }
            }
        }
    });
    let _ = lh;
}

/// Adds a composited layer's alpha to the coverage of the frame (alpha over).
fn add_cover(cover: &mut [u8], lb: &LayerBuf, op: f32, w: i32, h: i32) {
    let (lx, ly, lw) = (lb.x, lb.y, lb.w() as i32);
    let d = lb.pm.get().data();
    for y in 0..lb.h() as i32 {
        let gy = ly + y;
        if gy < 0 || gy >= h {
            continue;
        }
        for x in 0..lw {
            let gx = lx + x;
            if gx < 0 || gx >= w {
                continue;
            }
            let a = d[((y * lw + x) * 4 + 3) as usize] as f32 * op.clamp(0.0, 1.0);
            let c = &mut cover[(gy * w + gx) as usize];
            *c = (*c as f32 + a * (1.0 - *c as f32 / 255.0)).round().min(255.0) as u8;
        }
    }
}

thread_local! {
    /// How deep links are being followed (an expression reading one that reads another ...).
    static LINK_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Resolves an expression link (`l1.rot`, `t3.pos`, `c2.f1.value`, `c2.f1`, `this.f1`,
/// `f1`) at the expression layer's item-local time `t`. Loops are cut after a few levels.
fn resolve_link(sc: &crate::model::expr::Scope, path: &str, t: f64) -> Option<Val> {
    // SAFETY: see `Scope`: the pointers come from `Geo::ectx` and outlive the context.
    let (p, comp, me) = unsafe { (&*sc.p, &*sc.comp, &*sc.item) };
    let depth = LINK_DEPTH.with(|d| d.get());
    if depth > 6 {
        return None;
    }
    let parts: Vec<&str> = path.split('.').collect();
    let named = |key: &str| comp.items().find(|i| i.id == key || i.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(key)));
    let is_fx = |it: &Item, key: &str| it.fx.iter().any(|e| e.id.eq_ignore_ascii_case(key) || e.kind.eq_ignore_ascii_case(key));
    let (target, rest): (&Item, &[&str]) = match parts[0] {
        "this" | "self" | "thisLayer" => (me, &parts[1..]),
        k if is_fx(me, k) && named(k).is_none() => (me, &parts[..]),
        k => (named(k)?, &parts[1..]),
    };
    if rest.is_empty() {
        return None;
    }
    let g = Geo { p, comp };
    let tl = me.start + t - target.start;
    let x = g.ectx(target, None);
    LINK_DEPTH.with(|d| d.set(depth + 1));
    let out = (|| -> Option<Val> {
        let vc = g.vc();
        if is_fx(target, rest[0]) {
            let e = target.fx.iter().find(|e| e.id.eq_ignore_ascii_case(rest[0])).or_else(|| target.fx.iter().find(|e| e.kind.eq_ignore_ascii_case(rest[0])))?;
            let def = schema::effect(&e.kind)?;
            let name = rest.get(1).copied().unwrap_or("value");
            let prm = schema::find(def.params, name).or_else(|| def.params.first())?;
            return Some(match e.props.get(prm.name) {
                Some(a) => a.eval(tl, &x),
                None => schema::default_val(prm, vc),
            });
        }
        let prm = schema::item_prop(target.kind, rest[0])?;
        Some(match target.props.get(prm.name) {
            Some(a) => a.eval(tl, &x),
            None => schema::default_val(prm, vc),
        })
    })();
    LINK_DEPTH.with(|d| d.set(depth));
    out
}

/// Projects world points through the camera, then to output px. None when one is behind it.
fn project_quad(cam: &Cam, post: Transform, pts: &[light3d::V3; 4]) -> Option<[(f64, f64); 4]> {
    let mut q = [(0.0, 0.0); 4];
    for (i, c) in pts.iter().enumerate() {
        let (px, py) = cam.project(*c)?;
        let mut pt = Point::from_xy(px as f32, py as f32);
        post.map_point(&mut pt);
        q[i] = (pt.x as f64, pt.y as f64);
    }
    Some(q)
}

/// Combines two same-size premultiplied buffers pixel by pixel into `a`, in parallel.
fn mix_px(a: &mut Pixmap, b: &Pixmap, f: impl Fn(&[u8], &[u8]) -> [u8; 4] + Sync) {
    let w = a.width() as usize;
    let bd = b.data();
    a.data_mut().par_chunks_mut(w * 4).zip(bd.par_chunks(w * 4)).for_each(|(ra, rb)| {
        for (pa, pb) in ra.chunks_exact_mut(4).zip(rb.chunks_exact(4)) {
            let o = f(pa, pb);
            pa.copy_from_slice(&o);
        }
    });
}

fn apply_matte(lb: &mut LayerBuf, matte: Option<(&LayerBuf, f32)>, mode: MatteMode) {
    let (w, h) = (lb.w() as i32, lb.h() as i32);
    let inv = matches!(mode, MatteMode::AlphaInv | MatteMode::LumaInv);
    let luma = matches!(mode, MatteMode::Luma | MatteMode::LumaInv);
    let mut mask = vec![if inv { 255u8 } else { 0u8 }; (w * h) as usize];
    if let Some((m, op)) = matte {
        let md = m.pm.get().data();
        let mw = m.w() as i32;
        let mh = m.h() as i32;
        for y in 0..h {
            let my = y + lb.y - m.y;
            if my < 0 || my >= mh {
                continue;
            }
            for x in 0..w {
                let mx = x + lb.x - m.x;
                if mx < 0 || mx >= mw {
                    continue;
                }
                let i = ((my * mw + mx) * 4) as usize;
                let v = if luma { (0.2126 * md[i] as f32 + 0.7152 * md[i + 1] as f32 + 0.0722 * md[i + 2] as f32) * op } else { md[i + 3] as f32 * op };
                let v = v.clamp(0.0, 255.0) as u8;
                mask[(y * w + x) as usize] = if inv { 255 - v } else { v };
            }
        }
    }
    pixel::apply_alpha_mask(lb.pm.make_mut(), &mask);
}
