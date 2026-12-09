//! `stabilize`: After Effects' Warp Stabilizer.
//!
//! ```text
//! stabilize <clips> [smooth=50] [method=position|similarity|perspective] [result=smooth|nomotion]
//!                   [framing=stabilize|crop|autoscale|fill] [maxscale=150] [scale=100] [analyze]
//! stabilize <clips> off
//! ```
//!
//! The first call analyzes the clip's source range (cached, see
//! `analyze::stabilize`), keeps the measured motion in the project
//! (`Project::stabs`) and adds a `warpstab` effect; later calls (or
//! `fx c1.f2 smooth=80`) only change how it is smoothed and framed, like
//! After Effects' "Stabilizing" step that needs no new analysis.

use super::exec::{Exec, A};
use crate::model::anim::Anim;
use crate::model::project::*;
use crate::model::schema;
use crate::model::time::fmt_t;
use crate::model::value::Val;
use crate::render::stab;
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeMap;

const SETTINGS: &[(&str, &[&str])] = &[
    ("smooth", &["smooth", "smoothness"]),
    ("method", &["method"]),
    ("result", &["result"]),
    ("framing", &["framing", "frame"]),
    ("maxscale", &["maxscale", "max", "maximumscale"]),
    ("scale", &["scale", "additionalscale"]),
];

fn f4(v: f64) -> String {
    format!("{v:.4}")
}

impl<'a> Exec<'a> {
    pub fn c_stabilize(&mut self, a: &mut A) -> Result<()> {
        let usage = "stabilize <clip> [smooth=50] [method=position|similarity|perspective] [result=smooth|nomotion] [framing=stabilize|crop|autoscale|fill] [maxscale=150] [scale=100] | stabilize <clip> off";
        let spec = a.shift().ok_or_else(|| anyhow!(usage))?;
        let ids = self.targets(&spec)?;
        if ids.is_empty() {
            bail!("nothing to stabilize in '{spec}'");
        }
        let off = a.flag("off") || a.flag("del") || a.flag("remove") || a.flag("none");
        let again = a.flag("analyze") || a.flag("reanalyze");
        let mut set: Vec<(&'static str, String)> = vec![];
        for (name, keys) in SETTINGS {
            if let Some(v) = a.take(keys) {
                set.push((name, v.trim_end_matches('%').to_string()));
            }
        }
        if let Some((k, _)) = a.rest().first() {
            bail!("stabilize doesn't take {k}= ({usage})");
        }
        for id in ids {
            if off {
                self.unstabilize(&id)?;
            } else {
                self.stabilize_one(&id, &set, again)?;
            }
        }
        self.gc_stabs();
        Ok(())
    }

    fn unstabilize(&mut self, id: &str) -> Result<()> {
        let l = self.relocate(id)?;
        let it = self.item_mut_at(l);
        let before = it.fx.len();
        it.fx.retain(|e| e.kind != "warpstab");
        if it.fx.len() == before {
            self.warn(format!("{id} isn't stabilized"));
        } else {
            self.note(format!("~{id} warp stabilizer removed"));
        }
        Ok(())
    }

    /// Drops analyses no effect uses any more.
    fn gc_stabs(&mut self) {
        let mut used = std::collections::HashSet::new();
        for c in &self.p.comps {
            for it in c.items() {
                for e in it.fx.iter().filter(|e| e.kind == "warpstab") {
                    if let Some(k) = e.props.get("key") {
                        used.insert(k.v.str());
                    }
                }
            }
        }
        // undo restores them with the project; keep the ones still referenced
        self.p.stabs.retain(|k, _| used.contains(k));
    }

    fn stabilize_one(&mut self, id: &str, set: &[(&'static str, String)], again: bool) -> Result<()> {
        let l = self.relocate(id)?;
        let it = self.item_at(l).clone();
        if it.kind != ItemKind::Clip {
            bail!("{id} is a {}; the warp stabilizer works on video clips (precompose layers first, then stabilize the footage clip inside)", it.kind.name());
        }
        let media = it.src.as_deref().and_then(|s| self.p.media(s)).cloned().ok_or_else(|| anyhow!("{id} has no media"))?;
        if media.kind != MediaKind::Video || !media.has_video {
            bail!("{id} isn't video; there's no camera motion to stabilize");
        }
        let fps = if media.fps > 0.0 { media.fps.min(60.0) } else { self.fps() };
        let remapped = it.props.get("remap").is_some_and(|r| r.is_animated());
        let (t0, t1) = if remapped || media.dur <= 0.0 {
            (0.0, media.dur.max(it.src_in + it.dur * it.speed()))
        } else {
            (it.src_in, (it.src_in + it.dur * it.speed()).min(media.dur))
        };
        let key = format!("{}:{}-{}", media.id, f4(t0), f4(t1));
        let def = schema::effect("warpstab").ok_or_else(|| anyhow!("no warpstab effect"))?;
        let vc = self.vctx();
        // reuse the clip's stabilizer effect, else add one
        let existing = it.fx.iter().position(|e| e.kind == "warpstab");
        let have = existing.and_then(|i| it.fx[i].props.get("key")).map(|k| k.v.str()).is_some_and(|k| k == key && self.p.stabs.contains_key(&k));
        if !have || again {
            let mut opts = BTreeMap::new();
            opts.insert("mw".to_string(), media.w.to_string());
            opts.insert("mh".to_string(), media.h.to_string());
            opts.insert("fps".to_string(), f4(fps));
            opts.insert("t0".to_string(), f4(t0));
            opts.insert("t1".to_string(), f4(t1));
            let v = self.env.analyze(self.p, &media.id, "stabilize", &opts)?;
            let rows = v["frames"].as_array().cloned().unwrap_or_default();
            let num = |r: &serde_json::Value, i: usize| r.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
            let mut s = Stab {
                media: media.id.clone(),
                t0: v["t0"].as_f64().unwrap_or(t0),
                fps: v["fps"].as_f64().unwrap_or(fps),
                w: v["w"].as_u64().unwrap_or(640) as u32,
                h: v["h"].as_u64().unwrap_or(360) as u32,
                ..Default::default()
            };
            for r in &rows {
                s.sim.push([num(r, 1), num(r, 2), num(r, 3), num(r, 4)]);
                s.hom.push([num(r, 5), num(r, 6), num(r, 7), num(r, 8), num(r, 9), num(r, 10), num(r, 11), num(r, 12)]);
                s.conf.push(num(r, 13));
            }
            if s.sim.is_empty() {
                bail!("the stabilizer decoded no frames for {id}");
            }
            self.p.stabs.insert(key.clone(), s);
        }
        let l = self.relocate(id)?;
        let it = self.item_mut_at(l);
        let fx_id = match existing {
            Some(i) => it.fx[i].id.clone(),
            None => {
                let fid = it.next_sub("f");
                it.fx.push(Effect { id: fid.clone(), kind: "warpstab".into(), on: true, props: Default::default() });
                fid
            }
        };
        let e = it.fx.iter_mut().find(|e| e.id == fx_id).ok_or_else(|| anyhow!("lost {id}.{fx_id}"))?;
        e.on = true;
        e.props.insert("key".into(), Anim::new(Val::S(key.clone())));
        for (name, raw) in set {
            let p = schema::find(def.params, name).ok_or_else(|| anyhow!("warpstab has no {name}"))?;
            let v = schema::parse_val(p, raw, vc).map_err(|err| anyhow!("{name}: {err}"))?;
            e.props.insert(p.name.to_string(), Anim::new(schema::clamp_val(p, v)));
        }
        // what it did, measured from the corrections
        let get = |k: &str| e.props.get(k).map(|a| a.v.clone()).unwrap_or_else(|| schema::find(def.params, k).map(|p| schema::default_val(p, vc)).unwrap_or_default());
        let prm = stab::Params::parse(get("smooth").num(), &get("method").str(), &get("result").str(), &get("framing").str(), get("maxscale").num(), get("scale").num());
        let (start, src_in, speed) = (it.start, it.src_in, it.speed().max(1e-6));
        let s = self.p.stabs.get(&key).ok_or_else(|| anyhow!("lost the analysis of {id}"))?;
        let c = stab::compute(s, &prm);
        let secs = s.sim.len() as f64 / s.fps.max(1.0);
        let method = match prm.method {
            stab::Method::Position => "position",
            stab::Method::Similarity => "position, scale, rotation",
            stab::Method::Perspective => "perspective",
        };
        let result = if prm.nomotion { "no motion".to_string() } else { format!("smoothness {}%", prm.smooth) };
        let framing = match prm.framing {
            stab::Framing::AutoScale => format!("auto-scale {:.0}%", c.zoom * 100.0),
            stab::Framing::Crop => format!("cropped to {:.0}%", c.crop.unwrap_or(1.0) * 100.0),
            stab::Framing::Fill => "edges filled".to_string(),
            stab::Framing::Stabilize => "edges show".to_string(),
        };
        let weak: Vec<(f64, f64)> = c.weak.iter().map(|(a, b)| (s.t0 + (*a + 1) as f64 / s.fps, s.t0 + (*b + 2) as f64 / s.fps)).collect();
        let needed = c.needed;
        let fps_s = s.fps;
        self.note(format!("~{id}.{fx_id} warp stabilizer: {} s analyzed ({} frames at {} fps), {method}, {result}, {framing}", fmt_t(secs), c.inv.len(), crate::model::value::fmt_num(fps_s)));
        if prm.framing == stab::Framing::AutoScale && needed > prm.maxscale / 100.0 + 1e-6 {
            self.warn(format!("{id} needs {:.0}% to hide the moving edges but maxscale is {:.0}%: some frames show edges; raise maxscale, lower smooth, or use framing=fill", needed * 100.0, prm.maxscale));
        } else if needed > 1.25 && prm.framing == stab::Framing::AutoScale {
            self.warn(format!("{id} is scaled up {:.0}% to hide the edges (softer picture); a lower smooth= or method=position needs less", needed * 100.0));
        }
        let tl = |src: f64| start + (src - src_in) / speed;
        for (a, b) in weak.iter().take(4) {
            self.warn(format!("{id}: weak tracking {}-{} s (motion blur, a whip pan or a cut); check those frames with preview", fmt_t(tl(*a)), fmt_t(tl(*b))));
        }
        let l = self.relocate(id)?;
        if self.item_at(l).fx.iter().any(|e| e.on && e.kind == "stabilize") {
            self.warn(format!("{id} also has the quick FFmpeg stabilize effect; remove it (fx {id}.fN del) so they don't fight"));
        }
        Ok(())
    }
}
