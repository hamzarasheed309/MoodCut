//! After Effects compositions beyond new/use/set: the comp list and the nesting
//! tree (the Flowchart), Essential Properties (a precomp's properties published
//! so every nested instance sets its own: After Effects' Essential Graphics and
//! master properties), Trim Comp to Work Area, Open Layer Source, and the
//! Pre-compose options ("leave all attributes", the comp's full length).

use super::exec::{Exec, A};
use super::exec_props::{find_in, sub_list, sub_schema, unknown_prop, SubKind};
use crate::model::anim::Anim;
use crate::model::project::*;
use crate::model::schema::{self, P};
use crate::model::time::fmt_t;
use crate::model::value::fmt_num;
use anyhow::{anyhow, bail, Result};

/// The schema entry for an Essential Property `prop` of `it` (or of its sub-object `sub`).
pub(crate) fn exposed_schema(it: &Item, sub: Option<&str>, prop: &str) -> Result<&'static P> {
    match sub {
        Some(sid) => {
            let k = SubKind::from_prefix(sid.chars().next().unwrap_or(' ')).ok_or_else(|| anyhow!("'{sid}' isn't an effect, shape, mask or animator id (f1, s1, m1, x1)"))?;
            if k == SubKind::Afx {
                bail!("audio effect settings can't be Essential Properties");
            }
            let e = sub_list(it, k).iter().find(|e| e.id.eq_ignore_ascii_case(sid)).ok_or_else(|| anyhow!("{} has no '{sid}'", it.id))?;
            let sch = sub_schema(k, &e.kind);
            find_in(&sch, prop).ok_or_else(|| unknown_prop(&sch, prop, &format!("{} {}", sid, e.kind)))
        }
        None => {
            if it.kind == ItemKind::Text && find_in(&[&schema::ESS_TEXT], prop).is_some() {
                return Ok(&schema::ESS_TEXT);
            }
            let sch: Vec<&'static P> = schema::item_props(it.kind).iter().chain(schema::LAYER.iter()).collect();
            find_in(&sch, prop).ok_or_else(|| unknown_prop(&sch, prop, it.kind.name()))
        }
    }
}

fn valid_name(n: &str) -> bool {
    let mut ch = n.chars();
    ch.next().is_some_and(|c| c.is_ascii_alphabetic()) && ch.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl<'a> Exec<'a> {
    /// `comp list | tree | expose | unexpose | props | trim | open` (the rest of `comp`).
    pub fn c_comp_more(&mut self, sub: &str, a: &mut A) -> Result<()> {
        match sub {
            "list" | "ls" | "all" => {
                let lines: Vec<String> = self.p.comps.iter().map(|c| self.comp_line(c)).collect();
                for l in lines {
                    self.note(l);
                }
                Ok(())
            }
            "tree" | "flow" | "flowchart" => {
                let root = match a.shift() {
                    Some(k) => self.p.comp(&k).ok_or_else(|| anyhow!("unknown comp '{k}'"))?.id.clone(),
                    None => self.p.main.clone(),
                };
                let mut out = vec![];
                self.comp_tree(&root, 0, &mut out, &mut vec![]);
                for l in out {
                    self.note(l);
                }
                Ok(())
            }
            "expose" | "publish" | "essential" | "master" => self.c_expose(a),
            "unexpose" | "unpublish" => {
                let (cid, name) = match (a.shift(), a.shift()) {
                    (Some(x), Some(y)) => (self.p.comp(&x).ok_or_else(|| anyhow!("unknown comp '{x}'"))?.id.clone(), y),
                    (Some(x), None) => (self.comp.clone(), x),
                    _ => bail!("comp unexpose [comp] <Name|all>"),
                };
                let c = self.p.comp_mut(&cid).unwrap();
                let before = c.exposed.len();
                if name.eq_ignore_ascii_case("all") {
                    c.exposed.clear();
                } else {
                    let n = name.trim_start_matches('@');
                    c.exposed.retain(|e| !e.name.eq_ignore_ascii_case(n));
                }
                if c.exposed.len() == before {
                    bail!("{cid} has no Essential Property '{name}' (comp props {cid})");
                }
                self.note(format!("~{cid} Essential Properties: {}", before - self.p.comp(&cid).unwrap().exposed.len()));
                Ok(())
            }
            "props" | "properties" | "essentials" => {
                let k = a.shift().unwrap_or_else(|| self.comp.clone());
                let c = self.p.comp(&k).ok_or_else(|| anyhow!("unknown comp '{k}'"))?;
                if c.exposed.is_empty() {
                    self.note(format!("{} has no Essential Properties (comp expose {} <layer>.<prop> as=Name)", c.id, c.id));
                    return Ok(());
                }
                let lines: Vec<String> = c.exposed.iter().map(|e| format!("{} = {}{}.{} ({})", e.name, e.item, e.sub.as_ref().map(|s| format!(".{s}")).unwrap_or_default(), e.prop, self.exposed_value(c, e))).collect();
                let cid = c.id.clone();
                self.note(format!("{cid} Essential Properties (set <instance> Name=value, kf <instance> Name ...):"));
                for l in lines {
                    self.note(format!("  {l}"));
                }
                Ok(())
            }
            "trim" => {
                let k = a.shift().unwrap_or_else(|| self.comp.clone());
                let cid = self.p.comp(&k).ok_or_else(|| anyhow!("unknown comp '{k}'"))?.id.clone();
                let to = a.take(&["to"]).unwrap_or_else(|| "work".into()).to_ascii_lowercase();
                let c = self.p.comp_mut(&cid).unwrap();
                let (t0, t1) = match to.as_str() {
                    "work" | "workarea" => c.work.ok_or_else(|| anyhow!("{cid} has no work area (workarea 2 8, or comp trim {cid} to=content)"))?,
                    "content" | "layers" => (c.tracks.iter().flat_map(|t| t.items.iter()).map(|i| i.start).fold(f64::INFINITY, f64::min).min(c.content_end()), c.content_end()),
                    o => bail!("comp trim to=work|content, not {o}"),
                };
                if !(t1 > t0) {
                    bail!("nothing to trim to");
                }
                // items keep their place relative to the kept range; what falls outside is cut away
                for tr in c.tracks.iter_mut() {
                    tr.items.retain(|i| i.end() > t0 + 1e-6 && i.start < t1 - 1e-6);
                    for it in tr.items.iter_mut() {
                        if it.start < t0 {
                            let d = t0 - it.start;
                            it.src_in += d * it.speed();
                            it.dur -= d;
                            it.start = t0;
                            for an in it.props.values_mut() {
                                an.shift(-d);
                            }
                        }
                        if it.end() > t1 {
                            it.dur = t1 - it.start;
                        }
                        it.start -= t0;
                    }
                }
                for m in c.markers.iter_mut() {
                    m.t -= t0;
                }
                c.markers.retain(|m| m.t >= 0.0 && m.t <= t1 - t0);
                c.dur = Some(t1 - t0);
                c.work = None;
                self.note(format!("~{cid} trimmed to {}-{} ({})", fmt_t(t0), fmt_t(t1), fmt_t(t1 - t0)));
                Ok(())
            }
            "source" => {
                let k = a.shift().ok_or_else(|| anyhow!("comp source <precomp layer>"))?;
                let mut sub = A::from_pos(vec![k]);
                self.c_comp_more_open(&mut sub)
            }
            other => bail!("comp {other}? use: comp new|use|open|main|set|list|tree|dup|del|trim|expose|unexpose|props"),
        }
    }

    fn c_comp_more_open(&mut self, a: &mut A) -> Result<()> {
        let k = a.shift().unwrap_or_default();
        let item = self.item_id(&k).ok().and_then(|i| self.p.item(&i));
        let id = match item {
            Some(it) if it.kind == ItemKind::Comp => it.src.clone().unwrap_or_default(),
            Some(it) => bail!("{} is a {} layer, not a precomp", it.id, it.kind.name()),
            None => bail!("unknown precomp layer '{k}'"),
        };
        self.comp = id.clone();
        self.note(format!("active comp {id}"));
        Ok(())
    }

    fn comp_line(&self, c: &Comp) -> String {
        let layers = c.vtracks().flat_map(|t| t.items.iter()).count();
        let nested: Vec<String> = self.p.comps.iter().filter(|o| o.items().any(|i| i.kind == ItemKind::Comp && i.src.as_deref() == Some(&c.id))).map(|o| o.id.clone()).collect();
        let mut s = format!("{} '{}' {}x{}@{} {}s, {} layer(s)", c.id, c.name, c.w, c.h, fmt_num(c.fps), fmt_num((c.duration() * 100.0).round() / 100.0), layers);
        if c.id == self.p.main {
            s.push_str(", main");
        }
        if c.id == self.comp {
            s.push_str(", active");
        }
        if c.layers {
            s.push_str(", layer comp");
        }
        if !nested.is_empty() {
            s.push_str(&format!(", nested in {}", nested.join(",")));
        }
        if !c.exposed.is_empty() {
            s.push_str(&format!(", props: {}", c.exposed.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(",")));
        }
        s
    }

    fn comp_tree(&self, id: &str, depth: usize, out: &mut Vec<String>, seen: &mut Vec<String>) {
        let Some(c) = self.p.comp(id) else { return };
        let pad = "  ".repeat(depth);
        if seen.contains(&c.id) {
            out.push(format!("{pad}{} '{}' (loop)", c.id, c.name));
            return;
        }
        out.push(format!("{pad}{} '{}' {}x{} {}s", c.id, c.name, c.w, c.h, fmt_num((c.duration() * 100.0).round() / 100.0)));
        seen.push(c.id.clone());
        for it in c.items().filter(|i| i.kind == ItemKind::Comp) {
            let flags: Vec<&str> = [("collapse", "collapsed"), ("reverse", "reversed"), ("hold", "frozen")].iter().filter(|(k, _)| it.props.get(*k).is_some_and(|a| a.v.bool())).map(|(_, n)| *n).collect();
            out.push(format!("{pad}  {} at {}{}:", it.id, fmt_t(it.start), if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(", ")) }));
            if let Some(src) = &it.src {
                self.comp_tree(src, depth + 2, out, seen);
            }
        }
        seen.pop();
    }

    fn exposed_value(&self, c: &Comp, e: &Exposed) -> String {
        let Some(it) = c.items().find(|i| i.id == e.item) else { return "missing layer".into() };
        if e.sub.is_none() && e.prop == "text" {
            return format!("'{}'", it.text.clone().unwrap_or_default());
        }
        let props = match &e.sub {
            Some(sid) => match it.fx.iter().chain(&it.shapes).chain(&it.masks).chain(&it.anims).find(|s| &s.id == sid) {
                Some(s) => &s.props,
                None => return "missing".into(),
            },
            None => &it.props,
        };
        match props.get(&e.prop) {
            Some(a) => a.display(),
            None => exposed_schema(it, e.sub.as_deref(), &e.prop).map(|p| schema::default_val(p, self.vctx_of(self.ci())).display()).unwrap_or_default(),
        }
    }

    /// `comp expose [comp] <layer>.<prop> | <layer>.<fN|sN|mN|xN>.<param> | <text>.text [as=Name]`
    fn c_expose(&mut self, a: &mut A) -> Result<()> {
        let name = a.take(&["as", "name"]);
        let (cid, spec) = match (a.shift(), a.shift()) {
            (Some(x), Some(y)) => (self.p.comp(&x).ok_or_else(|| anyhow!("unknown comp '{x}'"))?.id.clone(), y),
            (Some(x), None) => (self.comp.clone(), x),
            _ => bail!("comp expose [comp] <layer>.<prop> [as=Name]  e.g. comp expose s2 t1.text as=Title | comp expose s2 g1.s1.fill as=Accent | comp expose s2 t1.f2.color as=Glow"),
        };
        let parts: Vec<&str> = spec.split('.').collect();
        let (layer, sub, prop) = match parts.as_slice() {
            [l, p] => (*l, None, *p),
            [l, s, p] => (*l, Some(s.to_ascii_lowercase()), *p),
            _ => bail!("'{spec}': use <layer>.<prop> or <layer>.<fN>.<param>"),
        };
        let c = self.p.comp(&cid).unwrap();
        let it = c
            .items()
            .find(|i| i.id == layer || i.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(layer)))
            .ok_or_else(|| anyhow!("{cid} has no layer '{layer}' (comp use {cid}; layer list)"))?;
        let p = exposed_schema(it, sub.as_deref(), prop)?;
        let item = it.id.clone();
        if let Some(e) = c.exposed.iter().find(|e| e.item == item && e.sub == sub && e.prop == p.name) {
            bail!("{item}{}.{} is already exposed as {}", sub.as_ref().map(|s| format!(".{s}")).unwrap_or_default(), p.name, e.name);
        }
        let name = match name {
            Some(n) => n,
            None => {
                let base = if p.name == "text" { it.name.clone().filter(|n| valid_name(n)).unwrap_or_else(|| "Text".into()) } else { p.name.to_string() };
                if c.exposed.iter().any(|e| e.name.eq_ignore_ascii_case(&base)) {
                    format!("{base}_{item}")
                } else {
                    base
                }
            }
        };
        if !valid_name(&name) {
            bail!("Essential Property names are one word (letters, digits, _): '{name}'");
        }
        if c.exposed.iter().any(|e| e.name.eq_ignore_ascii_case(&name)) {
            bail!("{cid} already has an Essential Property '{name}'");
        }
        let reserved: Vec<&'static P> = schema::NESTED.iter().chain(schema::LAYER.iter()).collect();
        if find_in(&reserved, &name).is_some() || matches!(name.to_ascii_lowercase().as_str(), "start" | "dur" | "end" | "in" | "name" | "track" | "parent" | "off" | "on" | "text") {
            bail!("'{name}' is a layer property of every precomp; pick another name (as=Title)");
        }
        let e = Exposed { name: name.clone(), item: item.clone(), sub: sub.clone(), prop: p.name.to_string() };
        let c = self.p.comp_mut(&cid).unwrap();
        c.exposed.push(e);
        let users: Vec<String> = self.p.comps.iter().flat_map(|o| o.items()).filter(|i| i.kind == ItemKind::Comp && i.src.as_deref() == Some(&cid)).map(|i| i.id.clone()).collect();
        self.note(format!(
            "~{cid} Essential Property {name} = {item}{}.{}{}",
            sub.map(|s| format!(".{s}")).unwrap_or_default(),
            p.name,
            if users.is_empty() { String::new() } else { format!(" (set it per instance: set {} {name}=...)", users.join(",")) }
        ));
        Ok(())
    }

    /// An Essential Property of a precomp layer's source comp named `key` (`Title` or `@Title`),
    /// with the schema of the property it stands for.
    pub(crate) fn exposed_prop(&self, item: &str, key: &str) -> Option<(Exposed, &'static P)> {
        let it = self.p.item(item)?;
        if it.kind != ItemKind::Comp {
            return None;
        }
        let c = self.p.comp(it.src.as_deref()?)?;
        let k = key.trim_start_matches('@');
        let e = c.exposed.iter().find(|e| e.name.eq_ignore_ascii_case(k))?;
        let inner = c.items().find(|i| i.id == e.item)?;
        let p = exposed_schema(inner, e.sub.as_deref(), &e.prop).ok()?;
        Some((e.clone(), p))
    }

    /// Sets an Essential Property on a precomp instance (`set c5 Title='Hello'`).
    pub(crate) fn set_exposed(&mut self, id: &str, key: &str, v: &str) -> Result<bool> {
        let Some((e, p)) = self.exposed_prop(id, key) else { return Ok(false) };
        let l = self.relocate(id)?;
        let cx = self.vctx_of(l.0);
        let val = if p.name == "text" && e.sub.is_none() { crate::model::value::Val::S(v.replace("\\n", "\n")) } else { schema::clamp_val(p, schema::parse_val(p, v, cx)?) };
        self.item_mut_at(l).props.insert(e.key(), Anim::new(val));
        Ok(true)
    }
}
