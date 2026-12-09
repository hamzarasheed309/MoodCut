//! `light`: After Effects' light layers, and ready-made lighting rigs.
//!
//! ```text
//! light [type=spot|point|parallel|ambient] [pos=x,y] [z=] [poi=x,y] [poiZ=] [intensity=] [color=]
//!       [cone=] [feather=] [falloff=] [shadows=1] [darkness=] [diffusion=] [at= dur=] [as=name]
//! light rig=studio|dramatic|soft|sun [at= dur=]
//! ```
//!
//! Lights light 3D layers only (rx, ry, z or 3d=1), as in After Effects; with
//! no light in a comp, layers show at full brightness. Their material
//! options (ambient, diffuse, specular, shininess, metal, castShadows,
//! acceptShadows, acceptLights) are ordinary layer properties.

use super::exec::{Exec, A};
use crate::model::project::*;
use crate::model::time::fmt_t;
use crate::model::value::fmt_num;
use anyhow::{bail, Result};

/// One light of a rig: its name and settings.
type LightSpec = (String, Vec<(String, String)>);

fn kv(pairs: &[(&str, String)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

/// Ready-made lighting setups (key, fill, ambient) in comp px.
fn rig(name: &str, cw: f64, ch: f64) -> Result<Vec<LightSpec>> {
    let n = fmt_num;
    let xy = |x: f64, y: f64| format!("{},{}", n(x), n(y));
    let center = xy(cw / 2.0, ch / 2.0);
    Ok(match name.to_ascii_lowercase().as_str() {
        "studio" | "product" | "threepoint" | "3point" => vec![
            ("Key Light".into(), kv(&[("type", "spot".into()), ("pos", xy(cw * 0.28, ch * 0.12)), ("z", n(-cw * 0.62)), ("poi", center.clone()), ("intensity", "110".into()), ("color", "#fff3e4".into()), ("cone", "75".into()), ("feather", "60".into()), ("shadows", "1".into()), ("diffusion", "14".into()), ("darkness", "70".into())])),
            ("Fill Light".into(), kv(&[("type", "point".into()), ("pos", xy(cw * 0.86, ch * 0.5)), ("z", n(-cw * 0.45)), ("intensity", "38".into()), ("color", "#dfe8ff".into())])),
            ("Ambient Light".into(), kv(&[("type", "ambient".into()), ("intensity", "22".into())])),
        ],
        "dramatic" | "noir" | "side" => vec![
            ("Key Light".into(), kv(&[("type", "spot".into()), ("pos", xy(cw * 0.02, ch * 0.3)), ("z", n(-cw * 0.2)), ("poi", center.clone()), ("intensity", "135".into()), ("cone", "60".into()), ("feather", "80".into()), ("shadows", "1".into()), ("diffusion", "6".into())])),
            ("Ambient Light".into(), kv(&[("type", "ambient".into()), ("intensity", "8".into())])),
        ],
        "soft" | "even" | "flat" => vec![
            ("Key Light".into(), kv(&[("type", "parallel".into()), ("pos", xy(cw * 0.5, -ch * 0.2)), ("z", n(-cw * 0.6)), ("poi", center.clone()), ("intensity", "70".into()), ("shadows", "1".into()), ("diffusion", "30".into()), ("darkness", "45".into())])),
            ("Ambient Light".into(), kv(&[("type", "ambient".into()), ("intensity", "45".into())])),
        ],
        "sun" | "outdoor" | "daylight" => vec![
            ("Sun".into(), kv(&[("type", "parallel".into()), ("pos", xy(cw * 0.1, -ch * 0.3)), ("z", n(-cw * 0.4)), ("poi", center.clone()), ("intensity", "100".into()), ("color", "#ffe2b8".into()), ("shadows", "1".into()), ("diffusion", "4".into()), ("darkness", "65".into())])),
            ("Sky".into(), kv(&[("type", "ambient".into()), ("intensity", "30".into()), ("color", "#a9bcff".into())])),
        ],
        other => bail!("unknown light rig '{other}' (studio dramatic soft sun)"),
    })
}

impl<'a> Exec<'a> {
    pub fn c_light(&mut self, a: &mut A) -> Result<()> {
        let track = self.take_track(a);
        let comp_dur = self.comp().duration();
        let (start, dur) = self.overlay_start_dur(a, if comp_dur > 0.0 { comp_dur } else { 10.0 })?;
        let alias = a.take(&["as", "name"]);
        let rig_name = a.take(&["rig", "preset", "setup"]);
        let (cw, ch) = (self.comp().w as f64, self.comp().h as f64);
        let rest = a.rest();
        let specs: Vec<LightSpec> = match rig_name {
            Some(r) => {
                if let Some((k, _)) = rest.first() {
                    bail!("light rig= takes no {k}=; change a light afterwards with set <id> {k}=...");
                }
                rig(&r, cw, ch)?
            }
            None => {
                let ty = rest.iter().find(|(k, _)| matches!(k.to_ascii_lowercase().as_str(), "type" | "lighttype" | "kind")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_else(|| "spot".into());
                let n = fmt_num;
                let has = |names: &[&str]| rest.iter().any(|(k, _)| names.iter().any(|x| x.eq_ignore_ascii_case(k)));
                // After Effects puts a new light up and to the left, in front of the layers
                let mut d: Vec<(String, String)> = vec![];
                if ty != "ambient" {
                    if !has(&["pos", "position", "p", "xy"]) {
                        d.push(("pos".into(), format!("{},{}", n(cw * 0.32), n(ch * 0.2))));
                    }
                    if !has(&["z"]) {
                        d.push(("z".into(), n(-cw * 0.55)));
                    }
                } else if !has(&["intensity"]) {
                    // a full-strength ambient light flattens everything: start low
                    d.push(("intensity".into(), "30".into()));
                }
                d.extend(rest.iter().cloned());
                let mut cs = ty.chars();
                let title = match cs.next() {
                    Some(f) => format!("{}{} Light", f.to_uppercase(), cs.as_str()),
                    None => "Spot Light".to_string(),
                };
                vec![(alias.clone().unwrap_or(title), d)]
            }
        };
        for (name, props) in specs {
            let mut it = self.new_item(ItemKind::Light, start, dur);
            it.name = Some(name);
            let id = it.id.clone();
            let tid = self.place_overlay(it, track.clone())?;
            self.apply_props(&id, &props)?;
            let ty = self.p.item(&id).and_then(|i| i.props.get("type")).map(|a| a.v.str()).unwrap_or_else(|| "spot".into());
            self.note(format!("+{id} light {ty} {tid} {}-{}", fmt_t(start), fmt_t(start + dur)));
            self.created.push(id);
        }
        let any3d = self.comp().items().any(|i| !i.kind.is_invisible() && (i.props.get("3d").is_some_and(|a| a.v.bool()) || ["rx", "ry", "z"].iter().any(|k| i.props.get(*k).is_some_and(|a| a.is_animated() || a.v.num().abs() > 1e-9))));
        if !any3d {
            self.note("  lights only light 3D layers: set 3d=1 on the layers to light (help 3d)");
        }
        Ok(())
    }
}
