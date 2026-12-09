//! After Effects' layer stack as MoodCut Script.
//!
//! ```text
//! layer list                                   the comp's layers, top first (#1), with their switches
//! layer <ids> up|down|front|back               Bring Layer Forward / Send Backward / to Front / to Back
//! layer <ids> to=N                             move to layer number N (1 = top)
//! layer <ids> solo=1 shy=1 lock=1 guide=1 preserve=1 effects=0 3d=1 mblur=1 blend=screen ...
//! comp new 'Motion' 1920x1080 30 layers        an After Effects comp: one layer per track, new layers on top
//! comp set layers=1                            turn a comp into one (every layer gets its own track)
//! ```
//!
//! Layers are the comp's visual items; their order is the order of their
//! video tracks (V1 at the bottom), and items sharing a track by time order.
//! Moving a layer inserts a track above or below the one it passes, so the
//! rest of the stack keeps its order; in a layer comp empty tracks close up.

use super::exec::{Exec, A};
use crate::model::project::*;
use crate::model::time::fmt_t;
use anyhow::{anyhow, bail, Result};
use std::collections::HashMap;

/// Video tracks of a comp, bottom first.
fn video_tracks(c: &Comp) -> Vec<Track> {
    c.vtracks().cloned().collect()
}

/// Writes video tracks back in this order (bottom first) as V1..Vn, renaming
/// references to the old track ids (ducking by a track, routing).
fn store_video(c: &mut Comp, tracks: Vec<Track>) {
    let mut rename: HashMap<String, String> = HashMap::new();
    let mut out: Vec<Track> = Vec::with_capacity(tracks.len());
    for (i, mut t) in tracks.into_iter().enumerate() {
        let new = format!("V{}", i + 1);
        if !t.id.is_empty() && t.id != new {
            rename.entry(t.id.clone()).or_insert_with(|| new.clone());
        }
        t.id = new;
        out.push(t);
    }
    if out.is_empty() {
        out.push(Track::new("V1", TrackKind::Video));
    }
    c.tracks.retain(|t| t.kind != TrackKind::Video);
    c.tracks.extend(out);
    c.sort_tracks();
    if rename.is_empty() {
        return;
    }
    let fix = |s: &mut String| {
        if let Some(n) = rename.get(s.as_str()) {
            *s = n.clone();
        }
    };
    for t in c.tracks.iter_mut() {
        if let Some(d) = t.duck.as_mut() {
            fix(&mut d.by);
        }
    }
    for b in c.buses.iter_mut() {
        if let Some(d) = b.duck.as_mut() {
            fix(&mut d.by);
        }
    }
}

/// Every visual layer of a comp, top of the stack first: (track index from the bottom, item).
pub fn stack(c: &Comp) -> Vec<(usize, &Item)> {
    let mut v: Vec<(usize, &Item)> = vec![];
    for t in c.vtracks() {
        let mut items: Vec<&Item> = t.items.iter().collect();
        items.sort_by(|a, b| a.start.total_cmp(&b.start));
        for it in items {
            v.push((t.index(), it));
        }
    }
    v.reverse();
    v
}

/// Gives every visual layer its own track, keeping the stacking order.
pub fn one_per_track(c: &mut Comp) {
    let tracks = video_tracks(c);
    let mut out: Vec<Track> = vec![];
    for t in tracks {
        if t.items.is_empty() {
            continue;
        }
        let mut items = t.items.clone();
        items.sort_by(|a, b| a.start.total_cmp(&b.start));
        for (k, it) in items.into_iter().enumerate() {
            let mut nt = t.clone();
            nt.items = vec![it];
            if k > 0 {
                // the first item keeps the track's id so references to it stay
                nt.id = String::new();
            }
            out.push(nt);
        }
    }
    store_video(c, out);
}

fn has_lock(it: &Item) -> bool {
    it.props.get("lock").is_some_and(|a| a.v.bool())
}

impl<'a> Exec<'a> {
    pub fn c_layer(&mut self, a: &mut A) -> Result<()> {
        let usage = "layer list | layer <ids> up|down|front|back | layer <ids> to=N | layer <ids> solo=1 shy=1 lock=1 guide=1 preserve=1 effects=0 ...";
        let spec = a.shift().ok_or_else(|| anyhow!(usage))?;
        if matches!(spec.to_ascii_lowercase().as_str(), "list" | "ls" | "stack") {
            return self.layer_list();
        }
        let ids = self.targets(&spec)?;
        if ids.is_empty() {
            bail!("no layers in '{spec}'");
        }
        let mut moved = false;
        let to = a.take(&["to", "index", "n"]);
        let words: Vec<String> = a.pos.drain(..).collect();
        for w in &words {
            let dir = match w.to_ascii_lowercase().as_str() {
                "up" | "forward" | "raise" => 1i32,
                "down" | "backward" | "back1" | "lower" => -1,
                "front" | "top" | "tofront" => 1000,
                "back" | "bottom" | "toback" => -1000,
                other => bail!("unknown layer action '{other}' ({usage})"),
            };
            self.restack(&ids, dir)?;
            moved = true;
        }
        if let Some(n) = to {
            let n: usize = n.parse().map_err(|_| anyhow!("to= is a layer number (1 = top)"))?;
            self.layer_to(&ids, n)?;
            moved = true;
        }
        let kvs = a.rest();
        if !kvs.is_empty() {
            for id in &ids {
                self.apply_props(id, &kvs)?;
                let what: Vec<String> = kvs.iter().map(|(k, v)| format!("{k}={v}")).collect();
                self.note(format!("~{id} {}", what.join(" ")));
            }
        }
        if !moved && kvs.is_empty() {
            bail!("{usage}");
        }
        Ok(())
    }

    /// `layer list`: the stack as After Effects' timeline shows it.
    fn layer_list(&mut self) -> Result<()> {
        let c = self.comp().clone();
        let st = stack(&c);
        let names: HashMap<String, String> = c.items().map(|i| (i.id.clone(), i.name.clone().unwrap_or_default())).collect();
        self.note(format!("{} '{}': {} layers, top first{}", c.id, c.name, st.len(), if c.layers { " (layer comp)" } else { "" }));
        for (n, (tix, it)) in st.iter().enumerate() {
            let b = |k: &str| it.props.get(k).is_some_and(|a| a.v.bool());
            let mut sw: Vec<String> = vec![];
            for (k, label) in [("solo", "solo"), ("shy", "shy"), ("lock", "locked"), ("guide", "guide"), ("preserve", "T"), ("3d", "3D"), ("mblur", "mblur")] {
                if b(k) {
                    sw.push(label.into());
                }
            }
            if it.props.get("effects").is_some_and(|a| !a.v.bool()) {
                sw.push("fx off".into());
            }
            if ["rx", "ry", "z"].iter().any(|k| it.props.get(*k).is_some_and(|a| a.is_animated() || a.v.num().abs() > 1e-9)) && !b("3d") {
                sw.push("3D".into());
            }
            if it.off {
                sw.push("hidden".into());
            }
            let mut line = format!("#{} {}", n + 1, it.id);
            if let Some(nm) = &it.name {
                line.push_str(&format!(" '{nm}'"));
            }
            line.push_str(&format!(" {} V{tix} {}-{}", it.kind.name(), fmt_t(it.start), fmt_t(it.end())));
            if let Some(m) = it.props.get("blend").map(|a| a.v.str()).filter(|m| m != "normal") {
                line.push_str(&format!(" mode={m}"));
            }
            if let Some(mt) = &it.matte {
                line.push_str(&format!(" matte={}:{:?}", mt.src, mt.mode).to_ascii_lowercase());
            }
            if let Some(p) = &it.parent {
                let pn = names.get(p).filter(|s| !s.is_empty()).map(|s| format!("({s})")).unwrap_or_default();
                line.push_str(&format!(" parent={p}{pn}"));
            }
            if !it.fx.is_empty() {
                line.push_str(&format!(" fx={}", it.fx.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>().join(",")));
            }
            if !sw.is_empty() {
                line.push_str(&format!(" [{}]", sw.join(" ")));
            }
            self.note(line);
        }
        Ok(())
    }

    /// Moves layers one step (±1) or to the front/back (±1000) of the stack.
    fn restack(&mut self, ids: &[String], dir: i32) -> Result<()> {
        // move the topmost first when raising (and the bottom first when lowering), so they keep their order
        let mut order: Vec<(usize, String)> = vec![];
        for id in ids {
            let l = self.relocate(id)?;
            if l.0 != self.ci() {
                bail!("{id} is in another comp (comp use {} first)", self.p.comps[l.0].id);
            }
            if self.p.comps[l.0].tracks[l.1].kind != TrackKind::Video {
                bail!("{id} is on an audio track; only visual layers stack");
            }
            order.push((self.p.comps[l.0].tracks[l.1].index(), id.clone()));
        }
        order.sort_by_key(|(i, _)| *i);
        if dir > 0 {
            order.reverse();
        }
        for (_, id) in order {
            self.move_layer(&id, dir)?;
        }
        Ok(())
    }

    fn move_layer(&mut self, id: &str, dir: i32) -> Result<()> {
        let ci = self.ci();
        let l = self.relocate(id)?;
        let from_id = self.p.comps[ci].tracks[l.1].id.clone();
        let c = &mut self.p.comps[ci];
        let mut tracks = video_tracks(c);
        let n = tracks.len();
        // its place in the stack, bottom first (track numbers may have gaps)
        let k = tracks.iter().position(|t| t.id == from_id).ok_or_else(|| anyhow!("lost {id}'s track"))?;
        let pos = tracks[k].items.iter().position(|i| i.id == id).ok_or_else(|| anyhow!("lost {id}"))?;
        let alone = tracks[k].items.len() == 1;
        // where the layer's new track goes (index in the list after removing it from its track)
        let target = match dir {
            1 if k + 1 < n => k + 2,
            -1 if k > 0 => k - 1,
            1000 => n,
            -1000 => 0,
            _ => {
                return Ok(()); // already at that end
            }
        };
        if alone && (target == k || target == k + 1) {
            return Ok(());
        }
        let it = tracks[k].items.remove(pos);
        let mut nt = Track::new("", TrackKind::Video);
        nt.items.push(it);
        tracks.insert(target.min(tracks.len()), nt);
        if alone || c.layers {
            tracks.retain(|t| !t.items.is_empty());
        }
        store_video(c, tracks);
        let to = self.relocate(id).map(|l| self.p.comps[ci].tracks[l.1].id.clone()).unwrap_or_default();
        let word = match dir {
            1 => "forward",
            -1 => "backward",
            1000 => "to the front",
            _ => "to the back",
        };
        self.note(format!("~{id} {word} ({to})"));
        Ok(())
    }

    /// Moves layers to layer number `n` (1 = top), as After Effects' layer index.
    fn layer_to(&mut self, ids: &[String], n: usize) -> Result<()> {
        if n == 0 {
            bail!("layer numbers start at 1 (the top layer)");
        }
        let ci = self.ci();
        for id in ids {
            let l = self.relocate(id)?;
            if l.0 != ci {
                bail!("{id} is in another comp");
            }
            // one track per layer first, so numbers and tracks agree
            one_per_track(&mut self.p.comps[ci]);
            let c = &mut self.p.comps[ci];
            let mut tracks = video_tracks(c);
            tracks.retain(|t| !t.items.is_empty());
            let k = tracks.iter().position(|t| t.items.iter().any(|i| i.id == *id)).ok_or_else(|| anyhow!("{id} isn't a visual layer"))?;
            let t = tracks.remove(k);
            let count = tracks.len() + 1;
            let n = n.min(count);
            // layer n from the top is index count - n from the bottom
            tracks.insert(count - n, t);
            store_video(c, tracks);
            self.note(format!("~{id} layer #{n}"));
        }
        Ok(())
    }

    /// A locked layer refuses edits (After Effects' lock switch), except
    /// unlocking it.
    pub(crate) fn check_locked(&self, spec: &str) -> Result<()> {
        let head = if spec.contains("..") { spec } else { spec.split('.').next().unwrap_or(spec) };
        let Ok(ids) = self.targets(head) else { return Ok(()) };
        for id in ids {
            if self.p.item(&id).is_some_and(has_lock) {
                bail!("{id} is locked (layer {id} lock=0 unlocks it)");
            }
        }
        Ok(())
    }
}

impl<'a> Exec<'a> {
    /// `link <ids> <prop> to=<ref> [mult=k] [add=k] [delay=s]`: After Effects' pick whip,
    /// written as an expression (`l1.rot`, `t3.pos`, `c2.f1.value`, `f1` for the layer's
    /// own expression control). `mult`/`add` scale and offset the linked value.
    pub fn c_link(&mut self, a: &mut A) -> Result<()> {
        let usage = "link <ids> <prop> to=<layer.prop | layer.fN.param | fN> [mult=1] [add=0]";
        let spec = a.shift().ok_or_else(|| anyhow!(usage))?;
        let prop = a.shift().ok_or_else(|| anyhow!(usage))?;
        let to = a.take(&["to", "from", "source"]).or_else(|| a.shift()).ok_or_else(|| anyhow!(usage))?;
        let mult = a.take(&["mult", "multiply", "x"]);
        let add = a.take(&["add", "plus", "offset"]);
        let head = to.split('.').next().unwrap_or("");
        let ids = self.targets(&spec)?;
        let known = matches!(head, "this" | "self" | "thisLayer") || self.comp().items().any(|i| i.id == head || i.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(head)));
        let own_fx = ids.iter().all(|id| self.p.item(id).is_some_and(|it| it.fx.iter().any(|e| e.id.eq_ignore_ascii_case(head) || e.kind.eq_ignore_ascii_case(head))));
        if !known && !own_fx {
            bail!("link: '{head}' isn't a layer of this comp or an effect of {spec} (use ids like l1, t3, or f1)");
        }
        let mut code = to.clone();
        if let Some(m) = &mult {
            code = format!("({code})*{m}");
        }
        if let Some(k) = &add {
            code = format!("({code})+{k}");
        }
        for id in ids {
            self.c_expr(&mut A::from_pos(vec![id.clone(), prop.clone(), code.clone()]))?;
            self.note(format!("~{id} {prop} linked to {to}"));
        }
        Ok(())
    }
}
