//! `vfx`: the effects people see in current videos, built in one line from
//! MoodCut's own layers, effects, precomps, mattes and keyframes (no HTML).
//! Every build is ordinary MoodCut Script: the reply names the layers and
//! effects it made, so the AI (or a person) can tweak any value afterwards.
//! `help vfx` explains how each one is made and how to combine them.

use super::exec::{Exec, A};
use crate::model::time::fmt_t;
use crate::model::value::fmt_num;
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeMap;

/// What a build needs: `Own` makes its own layers, `layer` works on target layers
/// (one or more), `optional` works on targets or, with none, on everything below an
/// adjustment layer it adds.
#[derive(Clone, Copy, PartialEq)]
pub enum Needs {
    Own,
    Layer,
    Optional,
}

pub struct Vfx {
    pub name: &'static str,
    pub alias: &'static [&'static str],
    pub group: &'static str,
    pub needs: Needs,
    pub dur: f64,
    /// Parameters it reads (besides at= dur= amount=).
    pub params: &'static str,
    pub desc: &'static str,
    /// How it is made (for help vfx: the recipe to learn from and recombine).
    pub how: &'static str,
}

macro_rules! v {
    ($n:expr, [$($a:expr),*], $g:expr, $needs:expr, $d:expr, $p:expr, $desc:expr, $how:expr) => {
        Vfx { name: $n, alias: &[$($a),*], group: $g, needs: $needs, dur: $d, params: $p, desc: $desc, how: $how }
    };
}

use Needs::*;

pub static VFX: &[Vfx] = &[
    // ---- hits and transitions (at = the cut or the beat; centered on it)
    v!("glitch", ["glitchhit", "datamosh", "digitalglitch"], "hit", Own, 0.5, "", "digital glitch burst over everything below (cuts, beat drops)",
        "adjustment layer: glitch (slices) + rgbsplit + displacemap by=noise + scanlines, amounts keyed in held steps"),
    v!("flash", ["whiteflash", "flashhit"], "hit", Own, 0.3, "color=", "a flash frame on a cut or a beat",
        "solid in add mode, opacity keyed 0 -> amount -> 0 (outCubic)"),
    v!("zoom", ["zoomtransition", "zoompunch", "zoomin"], "transition", Own, 0.6, "", "zoom-in transition through a cut: the outgoing shot rushes in, the next settles out",
        "adjustment layer: transform scale 100% -> 240% -> 100% (inCubic/outCubic) + zoomblur keyed with it; the cut lands at the peak"),
    v!("whip", ["whippan", "swish"], "transition", Own, 0.4, "dir=left|right|up|down", "whip-pan transition: the frame slides through with motion blur",
        "adjustment layer: offset (wrap-around) keyed a full frame each side of the cut + dirblur keyed 0 -> long -> 0"),
    v!("spin", ["spintransition", "rotate"], "transition", Own, 0.7, "", "spin transition: the frame turns a full circle through the cut",
        "adjustment layer: transform rot 0 -> 360 and scale 130% + zoomblur type=spin keyed"),
    v!("leak", ["lightleak", "leaktransition"], "transition", Own, 1.2, "color=", "warm light leak washing over a cut",
        "black solid in screen mode with lightleak, opacity 0 -> 1 -> 0"),
    v!("filmburn", ["burn", "burntransition"], "transition", Own, 1.0, "", "film burn: orange flares sweep through a cut",
        "black solid in screen mode: fractal noise (turbulent, fast) + colorama fire palette, opacity 0 -> 1 -> 0"),
    v!("ink", ["inkreveal", "liquidreveal", "organicreveal"], "transition", Layer, 1.2, "", "the layer appears through spreading ink blots",
        "a white solid with fractal noise + threshold keyed 1 -> 0 + soft blur, used as the layer's luma track matte"),
    v!("shatter", ["explode", "breakglass"], "transition", Layer, 2.0, "pattern=glass|squares|bricks|triangles", "the layer breaks into shards that fly apart at at=",
        "shatter effect on the layer (force at the center, gravity, spin) + a white flash at the break"),
    v!("disintegrate", ["thanos", "dust", "dissolveaway"], "transition", Layer, 1.6, "", "the layer drifts away as dust from one side",
        "scatterize keyed 0 -> far with a sweep, so grains leave from the leading side first"),
    v!("blurreveal", ["unblur", "focusin"], "transition", Layer, 0.7, "", "the layer comes into focus (blur, scale and fade settle)",
        "anim blurIn + transform scale 108% -> 100% (outCubic)"),
    // ---- text treatments (on a text layer, or text='...' makes one)
    v!("neon", ["neontext", "neonsign"], "text", Optional, 4.0, "text= color= flicker=1", "glowing neon tube type",
        "text with fill (light tint) + outerglow (the color) + glow (wide bloom); flicker=1 adds anim flicker"),
    v!("chrome", ["chrometext", "metal", "liquidchrome"], "text", Optional, 4.0, "text=", "polished chrome type with a light sweep",
        "gradient fill (white to steel) + bevel + environment reflection + lightsweep keyed across + drop shadow"),
    v!("glitchtext", ["textglitch", "decodeglitch"], "text", Optional, 3.0, "text= color=", "type that decodes from scrambled letters while glitching",
        "anim decode + rgbsplit keyed in steps + displacemap noise"),
    v!("hologram", ["holo", "holographic"], "text", Optional, 4.0, "text= color=", "flickering blue hologram (type, logos, UI)",
        "fill (the color) + scanlines + rgbsplit + glow + grain, opacity expression flickers with noise"),
    v!("firetext", ["burningtext", "flames"], "text", Optional, 4.0, "text=", "burning type with flames licking up",
        "the type in a warm fill with outerglow; a duplicate in add mode with turbulence, upward dirblur and red glow (the flames)"),
    v!("liquid", ["liquidtext", "melt", "goo"], "text", Optional, 4.0, "text=", "type that wobbles like liquid / molten blobs",
        "turbulence (slow evolution) + blobbylize (soft, lit)"),
    v!("scribble", ["scribbletext", "doodletext", "marker"], "text", Optional, 3.0, "text= color=", "hand-drawn marker scribble filling the shape, drawn on",
        "scribble effect paint=replace, end keyed 0 -> 100"),
    v!("title3d", ["3dtitle", "extruded"], "text", Own, 6.0, "text= color=", "extruded 3D title on a floor with studio lights, an orbiting camera and a light sweep",
        "comp layers: floor solid (3d, rx=90), extruded text castShadows=on, light rig=studio, camera move=orbit, lightsweep keyed"),
    // ---- looks (on target layers, or an adjustment layer over everything)
    v!("film", ["filmlook", "cinematic", "kodak"], "look", Optional, 0.0, "bars=1", "cinematic film look: halation, filmic contrast, soft highlights, grain, vignette (bars=1 adds 2.39 bars)",
        "halation + filmcurve + softclip + noise + vignette (+ letterbox)"),
    v!("vhs", ["vhslook", "tape", "retrotape"], "look", Optional, 0.0, "", "worn VHS tape: color bleed, wobble, scanlines, noise",
        "rgbsplit + wave (slow, tiny) + blur + saturation + scanlines + noise"),
    v!("crt", ["crtmonitor", "oldtv"], "look", Optional, 0.0, "", "curved CRT monitor with scanlines and glow",
        "bulge + scanlines + rgbsplit + glow + vignette"),
    v!("dreamy", ["dream", "soft", "bloomlook"], "look", Optional, 0.0, "", "soft dreamy bloom with a warm leak",
        "glow (wide, low threshold) + exposure lift + saturation + lightleak"),
    v!("cyberpunk", ["neonlook", "synth"], "look", Optional, 0.0, "", "teal-magenta neon grade with bloom and fringing",
        "duotone (deep purple to cyan, partial) + glow tinted magenta + rgbsplit + vignette"),
    v!("noir", ["blackwhite", "monochrome"], "look", Optional, 0.0, "", "hard black-and-white film noir",
        "blackandwhite + S curves + vignette + grain"),
    v!("comic", ["cartoonlook", "halftonecomic"], "look", Optional, 0.0, "", "comic book: flat cel shading, ink lines, halftone dots",
        "cartoon + halftone (partial)"),
    v!("thermal", ["heatvision", "infrared"], "look", Optional, 0.0, "", "thermal camera false color",
        "colorama palette=thermal"),
    v!("nightvision", ["nvg", "greenvision"], "look", Optional, 0.0, "", "green night-vision goggles",
        "blackandwhite + tint black->green + noise + scanlines + vignette"),
    v!("xray", ["x-ray", "negativeglow"], "look", Optional, 0.0, "", "glowing X-ray negative",
        "invert + blackandwhite + tint to icy blue + glow"),
    v!("duotone", ["duo", "twotone"], "look", Optional, 0.0, "color= color2=", "two-color poster grade (brand colors)",
        "duotone (color2 shadows, color highlights) + fine grain"),
    v!("print", ["risograph", "riso", "halftoneprint"], "look", Optional, 0.0, "", "risograph print: halftone, few colors, grain",
        "halftone (color) + posterize + noise"),
    v!("kaleidoscope", ["kaleido", "trip", "mirrorworld"], "look", Optional, 0.0, "", "turning kaleidoscope with cycling hues",
        "kaleido with angle keyed + hue shift keyed"),
    v!("shake", ["camerashake", "handheld", "earthquake"], "look", Own, 0.0, "", "camera shake over everything below (amount scales it)",
        "adjustment layer: transform scale 106% with wiggle expressions on offset and rot"),
    v!("spotlight", ["focusspot", "vignettefocus"], "look", Own, 0.0, "x= y= w= h=", "darkens everything outside an oval to point at something (x,y,w,h fractions)",
        "adjustment layer with an inverted, feathered ellipse mask: exposure down + desaturate"),
    v!("glasscard", ["glassmorphism", "frosted"], "look", Own, 0.0, "w= h= x= y=", "frosted-glass card over the picture (glassmorphism)",
        "adjustment layer with a rounded rect mask: blur + exposure + saturation; a rect shape with a faint fill and hairline stroke + shadow"),
    // ---- elements and backgrounds (new layers)
    v!("meshgradient", ["gradientbg", "fluidgradient", "aurora"], "element", Own, 0.0, "color= color2=", "slowly flowing mesh gradient background",
        "solid: fractal noise (huge, smooth, slow) colored color2 -> color + heavy blur + fine grain"),
    v!("retrogrid", ["synthwave", "outrun", "vaporwave"], "element", Own, 0.0, "color=", "synthwave sunset: gradient sky, glowing sun, neon grid floor scrolling toward you",
        "gradient solid + ellipse shape with gradient and glow + a 3D solid (rx=80) with grid lines whose offset is keyed + glow"),
    v!("starfield", ["stars", "space"], "element", Own, 0.0, "", "drifting starfield",
        "black solid with starburst (slow)"),
    v!("hyperspace", ["warpspeed", "lightspeed"], "element", Own, 0.0, "", "jump to lightspeed: stars stretch into streaks",
        "black solid with starburst (fast, streaked) + glow"),
    v!("embers", ["sparks", "fireflies"], "element", Own, 0.0, "color=", "glowing embers rising over the picture",
        "black solid in screen mode: particles (sparks rising from the bottom edge, warm colors) + glow"),
    v!("bokeh", ["bokehlights", "lights"], "element", Own, 0.0, "color= color2=", "soft drifting bokeh lights",
        "black solid in screen mode: particles (big soft discs, slow) + blur"),
    v!("snow", ["snowfall"], "element", Own, 0.0, "", "snow falling over everything",
        "adjustment layer with snowfall"),
    v!("rain", ["rainfall"], "element", Own, 0.0, "", "rain streaks over everything",
        "adjustment layer with rainfall"),
    v!("godrays", ["lightrays", "volumetric"], "element", Optional, 0.0, "x= y= (comp px)", "god rays streaming from a light through the bright parts",
        "lightrays on the layer (or an adjustment layer) from x,y"),
    v!("orb", ["energyorb", "plasma", "portal"], "element", Own, 0.0, "color= size=", "pulsing energy orb with rings",
        "black solid in add mode: turbulent fractal noise inside a feathered ellipse mask + glow + radiowaves"),
    v!("lightning", ["bolt", "electricity", "strike"], "element", Own, 0.0, "color= x=", "lightning strikes from the top with a flash",
        "black solid in add mode with lightning + an exposure flash on an adjustment layer"),
    v!("visualizer", ["audiovisualizer", "spectrumring", "musicviz"], "element", Own, 0.0, "layer=<audio> logo=<layer> color= color2=", "music visualizer: a spectrum ring and a waveform dancing to a sound; logo= pulses a layer on the bass",
        "solid: audiospectrum (circle, paint=replace) + audiowaveform (line) + glow; logo= uses audiokeys bands=3 and links the logo's scale to the bass slider"),
    v!("hud", ["scifi", "interface", "targeting"], "element", Own, 0.0, "color=", "sci-fi HUD: rings, pings and a fine grid",
        "black solid in screen mode: radiowaves + circles + grid + glow"),
    v!("speedlines", ["animelines", "focuslines", "manga"], "element", Own, 0.0, "", "anime speed lines rushing toward the center",
        "white solid: fractal noise smeared by dirblur, threshold, polar coordinates to rays, unmult, cleared center (inverted ellipse mask), add mode"),
    v!("liquidbg", ["blobs", "liquidbackground", "lavalamp"], "element", Own, 0.0, "color= color2=", "liquid lava-lamp blobs background",
        "solid: fractal noise + blobbylize + tint (color2 to color)"),
    v!("caustics", ["underwater", "water"], "element", Optional, 0.0, "color=", "the picture seen under moving water, with caustic light",
        "caustics on the layer (or an adjustment layer)"),
    v!("parallax", ["2.5d", "dollyzoom", "pushin"], "element", Layer, 0.0, "", "slow 3D push-in on layered artwork (2.5D parallax)",
        "the layers become 3D (set 3d=1) and a camera pushes in (camera move=pushin)"),
];

pub fn find(name: &str) -> Option<&'static Vfx> {
    let l = name.to_ascii_lowercase().replace(['-', '_', ' '], "");
    VFX.iter().find(|v| v.name == l || v.alias.iter().any(|a| a.replace(['-', '_'], "") == l))
}

/// `help vfx`: the effect design guide and every build with its recipe.
pub fn help() -> String {
    let mut s = String::from(GUIDE);
    s.push_str("\nTHE BUILDS (vfx <name> [targets] [at= dur= amount= color= color2= text= ...]; vfx list):\n");
    let mut group = "";
    for v in VFX {
        if v.group != group {
            group = v.group;
            s.push_str(&format!("[{}]\n", group));
        }
        let tgt = match v.needs {
            Layer => " <layers>",
            Optional => " [layers]",
            Own => "",
        };
        let al = if v.alias.is_empty() { String::new() } else { format!(" (aka {})", v.alias.join(" ")) };
        let ps = if v.params.is_empty() { String::new() } else { format!(" {}", v.params) };
        s.push_str(&format!(" vfx {}{tgt}{ps}{al}: {}. Made of: {}.\n", v.name, v.desc, v.how));
    }
    s
}

pub const GUIDE: &str = "Native effects: build what current videos use from MoodCut's own layers, effects, precomps and keyframes, not HTML.
Everything below renders in the engine at any size, stays editable value by value, and combines freely. HTML graphics (help graphics) are for
what layers can't do (web layouts, charts from data, CSS typography systems, three.js scenes); try native first.

HOW EFFECTS ARE BUILT (the grammar every look below follows):
1 STACK: plate (footage / background) -> grade (look on the clip or an adjustment layer) -> texture (grain, leaks, dust in screen/add/overlay)
  -> elements (type, shapes, particles) -> treatment of the elements (glow, shadow, sweep) -> finishing adjustment layer (vignette, bars) on top.
  An adjustment layer applies its effects to everything below it on its time span: the way to treat a whole section at once (looks, hits, shakes).
2 BLEND MODES carry light: screen / add for light, fire, leaks, particles and flares shot on black; multiply for shadows, paper and dirt;
  overlay / softlight for texture and contrast; difference for graphic inversions. (fx unmult turns black to transparent without a blend mode.)
3 MATTES carry shape: matte <layer> <matteLayer> luma|alpha shows a layer through another (type filled with video, ink and brush reveals,
  shapes wiping in). Masks (help masks) cut or window: an adjustment layer with a mask only treats inside it (blur a face, a spotlight, glass).
4 PRECOMPS carry structure: precomp <ids> groups a build so it moves, times and gets treated as one; collapse=1 keeps it sharp and lets its
  blend modes reach the layers below; comp expose publishes text/colors so one precomp becomes a template (help layers).
5 TIME carries energy: hits last 0.2-0.6 s and sit on the cut or the beat (beats <music> gives them); key amounts in held steps (@hold) for
  digital chaos, eased (outExpo, inOutCubic) for organic moves; echo, posterizetime, timewarp and timedisplacement play with time itself.
6 LINKS carry rhythm: audiokeys <music> bands=3 makes sliders that follow the bass, mids and treble; link <ids> <prop> to=<null>.fN mult= add=
  drives scale, glow, opacity or any effect value from the sound (expr wiggle(f,a) for random life).
7 LAYER MAPS: effects with map= / with= / from= read another layer where it sits in the frame (displacemap, gradientwipe, compoundblur,
  glass, carddance, caustics, timedisplacement, blend, calculations, setmatte, colorlink, texturize, differencematte, matchgrain): a hidden
  (off=1) fractal, gradient or wave world layer becomes the shape of a distortion, a wipe or a time slice.
COMBINING: one look per piece, two or three signature moves repeated (the same hit on every drop), effects motivated by the music and the
  story. Restraint reads expensive: amounts below the maximum, a hit shorter than you think, grain and halation subtle.
PLACEMENT: builds go on a new track above what plays at that time; track=V1 (a free track) puts a background build lower.
VERIFY: preview n=8 around each build (preview t=<at> for hits), then check before render.";

struct V {
    at: f64,
    dur: f64,
    cw: f64,
    ch: f64,
    s: f64,
    amt: f64,
    color: String,
    color2: String,
    font: Option<String>,
    top: usize,
    tag: u64,
    fx: BTreeMap<String, u32>,
    p: BTreeMap<String, String>,
    lines: Vec<String>,
}

impl V {
    fn n(&self, v: f64) -> String {
        fmt_num((v * 1000.0).round() / 1000.0)
    }
    fn px(&self, v: f64) -> String {
        self.n(v * self.s)
    }
    fn a(&self, v: f64) -> String {
        self.n(v * self.amt)
    }
    fn track(&mut self) -> String {
        let t = format!("V{}", self.top);
        self.top += 1;
        t
    }
    fn alias(&self, base: &str) -> String {
        format!("{base}_{}", self.tag)
    }
    /// The next effect id of a layer (`f3`), counting this build's own.
    fn f(&mut self, layer: &str) -> String {
        let n = self.fx.entry(layer.to_string()).or_insert(0);
        *n += 1;
        format!("{layer}.f{n}")
    }
    fn l(&mut self, s: impl Into<String>) {
        self.lines.push(s.into());
    }
    fn take(&mut self, k: &str, d: &str) -> String {
        self.p.remove(k).unwrap_or_else(|| d.to_string())
    }
    /// A new full-span adjustment layer on top, named.
    fn adjust(&mut self, base: &str, st: f64, d: f64) -> String {
        let a = self.alias(base);
        let t = self.track();
        self.l(format!("adjust {t} at={} dur={} as={a}", self.n(st), self.n(d)));
        a
    }
    fn solid(&mut self, base: &str, color: &str, st: f64, d: f64, extra: &str) -> String {
        let a = self.alias(base);
        let t = self.track();
        self.l(format!("solid {color} {t} at={} dur={} as={a}{}", self.n(st), self.n(d), if extra.is_empty() { String::new() } else { format!(" {extra}") }));
        a
    }
}

fn q(s: &str) -> String {
    super::lex::quote(s)
}

impl<'a> Exec<'a> {
    /// `vfx list | vfx <name> [targets] [at= dur= amount= color= color2= text= ...]`
    pub fn c_vfx(&mut self, a: &mut A) -> Result<()> {
        let name = a.shift().unwrap_or_else(|| "list".into());
        if matches!(name.to_ascii_lowercase().as_str(), "list" | "ls" | "help") {
            let mut group = "";
            let mut out = vec![];
            for v in VFX {
                if v.group != group {
                    group = v.group;
                    out.push(format!("[{group}]"));
                }
                out.push(format!("  {} {}{}: {}", v.name, match v.needs { Layer => "<layers> ", Optional => "[layers] ", Own => "" }, v.params, v.desc));
            }
            for l in out {
                self.note(l);
            }
            self.note("how each is made, and how to combine them: help vfx".to_string());
            return Ok(());
        }
        let def = find(&name).ok_or_else(|| {
            let hint = crate::model::schema::suggest(VFX.iter().map(|v| v.name), &name).map(|h| format!(" Did you mean '{h}'?")).unwrap_or_default();
            anyhow!("unknown vfx '{name}'.{hint} (vfx list, help vfx)")
        })?;
        let targets: Vec<String> = match a.shift() {
            Some(spec) => self.targets(&spec)?,
            None => vec![],
        };
        if def.needs == Layer && targets.is_empty() {
            bail!("vfx {} needs the layer(s) to work on: vfx {} <ids> ...", def.name, def.name);
        }
        if def.needs == Own && !targets.is_empty() {
            bail!("vfx {} makes its own layers and takes no targets", def.name);
        }
        let comp_dur = self.comp().duration().max(0.1);
        let first = targets.first().and_then(|t| self.item_span(t));
        let hitlike = matches!(def.group, "hit" | "transition");
        let at_given = a.take(&["at", "start", "t"]);
        let at = match &at_given {
            Some(s) => self.time(s)?,
            None => match first {
                Some((s0, _)) => s0,
                None if hitlike => bail!("vfx {} needs at=<time> (the cut or the beat it lands on)", def.name),
                None => 0.0,
            },
        };
        let dur = match a.take(&["dur", "duration"]) {
            Some(s) => self.time(&s)?,
            None if def.dur > 0.0 => def.dur,
            None => match first {
                Some((s0, e0)) => (e0 - s0).max(0.1),
                None => (comp_dur - at).max(1.0),
            },
        };
        let amt = a.take(&["amount", "intensity", "strength"]).map(|v| v.trim_end_matches('%').parse::<f64>().map(|x| if v.ends_with('%') { x / 100.0 } else { x })).transpose()?.unwrap_or(1.0).clamp(0.0, 5.0);
        let brand = self.p.brand.clone();
        // the brand kit colors the designed elements (not flashes, leaks or fire)
        let branded = matches!(def.name, "neon" | "hologram" | "scribble" | "glitchtext" | "duotone" | "meshgradient" | "retrogrid" | "hud" | "orb" | "visualizer" | "bokeh" | "liquidbg" | "title3d");
        let color = a.take(&["color", "c", "c1"]).or_else(|| brand.accent.clone().filter(|_| branded)).unwrap_or_else(|| default_color(def.name).to_string());
        let color2 = a.take(&["color2", "c2"]).or_else(|| brand.primary.clone().filter(|_| branded)).unwrap_or_else(|| default_color2(def.name).to_string());
        let mut p: BTreeMap<String, String> = a.rest().into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).collect();
        // `vfx neon 'HELLO'` = text='HELLO'
        if !a.pos.is_empty() {
            p.entry("text".into()).or_insert_with(|| a.pos.join(" "));
            a.pos.clear();
        }
        let (cw, ch) = (self.comp().w as f64, self.comp().h as f64);
        let span_end = if hitlike && targets.is_empty() { at + dur / 2.0 } else { at + dur };
        let span_start = if hitlike && targets.is_empty() { (at - dur / 2.0).max(0.0) } else { at };
        let top = match a.take(&["track"]) {
            Some(t) => super::exec::parse_track_spec(&t).map(|(_, i)| i).ok_or_else(|| anyhow!("track= a video track like V2"))?,
            None => self.top_track_index(span_start, span_end),
        };
        let mut fx = BTreeMap::new();
        for t in &targets {
            let it = self.p.item(t).ok_or_else(|| anyhow!("unknown layer {t}"))?;
            let n = it.fx.iter().filter_map(|e| e.id.strip_prefix('f').and_then(|d| d.parse::<u32>().ok())).max().unwrap_or(0);
            fx.insert(t.clone(), n);
        }
        let mut v = V { at, dur, cw, ch, s: cw.min(ch) / 1080.0, amt, color, color2, font: brand.font.clone(), top, tag: self.p.seq + 1, fx, p, lines: vec![] };
        build(def, &mut v, &targets, self)?;
        if !v.p.is_empty() {
            bail!("vfx {}: unknown parameter(s) {} (it takes: at= dur= amount= {})", def.name, v.p.keys().cloned().collect::<Vec<_>>().join(", "), def.params);
        }
        let script = v.lines.join("\n");
        let cur = self.comp.clone();
        let made = self.run_sub(&cur, &script, true).map_err(|e| anyhow!("vfx {}: {e}", def.name))?;
        let on = if targets.is_empty() { String::new() } else { format!(" on {}", targets.join(",")) };
        self.note(format!("vfx {}{on} {}-{}: {}", def.name, fmt_t(span_start), fmt_t(span_end), def.how));
        if !made.is_empty() {
            self.note(format!("  made {} (tweak with fx <id>.fN param=, kf, set; preview t={})", made.join(","), fmt_num((at * 100.0).round() / 100.0)));
        }
        for id in made {
            if !self.created.contains(&id) {
                self.created.push(id);
            }
        }
        Ok(())
    }

    /// The video track index above every layer overlapping a span (for builds that go on top).
    fn top_track_index(&self, t0: f64, t1: f64) -> usize {
        let c = self.comp();
        let mut top = 0;
        for tr in c.vtracks() {
            let idx = tr.index();
            if tr.items.iter().any(|i| i.start < t1 && i.end() > t0) {
                top = top.max(idx);
            }
        }
        top + 1
    }
}

fn default_color(name: &str) -> &'static str {
    match name {
        "neon" | "hologram" | "hud" | "orb" | "lightning" => "#3fd0ff",
        "embers" | "firetext" => "#ffb347",
        "retrogrid" => "#ff2e88",
        "duotone" => "#ffd166",
        "meshgradient" | "liquidbg" | "bokeh" | "visualizer" => "#ff5f6d",
        "glitchtext" => "#ffffff",
        "scribble" => "#ffffff",
        "flash" => "#ffffff",
        "leak" => "#ff7a18",
        _ => "#ffffff",
    }
}

fn default_color2(name: &str) -> &'static str {
    match name {
        "duotone" => "#1b1464",
        "meshgradient" | "liquidbg" => "#2b1b8f",
        "bokeh" => "#ffd166",
        "visualizer" => "#3fd0ff",
        _ => "#1b1464",
    }
}

/// One `text` layer for text builds given text= (or the targets).
fn text_targets(v: &mut V, targets: &[String], size: f64) -> Vec<String> {
    if targets.is_empty() && !v.p.contains_key("text") {
        return vec![];
    }
    if let Some(txt) = v.p.remove("text") {
        let a = v.alias("type");
        let t = v.track();
        let font = v.font.clone().map(|f| format!(" font={}", q(&f))).unwrap_or_default();
        v.l(format!("text {} {t} at={} dur={} size={} weight=800 color=#ffffff{font} as={a}", q(&txt), v.n(v.at), v.n(v.dur), v.px(size)));
        v.fx.insert(a.clone(), 0);
        return vec![a];
    }
    targets.to_vec()
}

/// Effects of a look: on each target, or an adjustment layer over the span.
fn look(v: &mut V, targets: &[String], base: &str, fx: &[String]) -> Vec<String> {
    let layers = if targets.is_empty() {
        let (st, d) = (v.at, v.dur);
        vec![v.adjust(base, st, d)]
    } else {
        targets.to_vec()
    };
    for l in &layers {
        for e in fx {
            let _ = v.f(l);
            v.l(format!("fx {l} {e}"));
        }
    }
    layers
}

fn build(def: &Vfx, v: &mut V, targets: &[String], ex: &Exec) -> Result<()> {
    let (cw, ch) = (v.cw, v.ch);
    let (d, at) = (v.dur, v.at);
    let st = (at - d / 2.0).max(0.0);
    let rel = |t: &str| -> f64 { ex.p.item(t).map(|i| (at - i.start).max(0.0)).unwrap_or(0.0) };
    if def.group == "text" && def.needs == Optional && targets.is_empty() && !v.p.contains_key("text") {
        bail!("vfx {} works on text layers: vfx {} <text layer> or vfx {} text='...'", def.name, def.name, def.name);
    }
    match def.name {
        // ------------------------------------------------------------------ hits & transitions
        "glitch" => {
            let a = v.adjust("glitch", st, d);
            v.l(format!("fx {a} glitch amount=0 slices=16 speed=24"));
            v.l(format!("fx {a} rgbsplit amount=0"));
            v.l(format!("fx {a} displacemap by=noise h=0 v=0 scale={} speed=12", v.px(40.0)));
            v.l(format!("fx {a} scanlines spacing=3 opacity=0.25"));
            let k = |f: f64| fmt_num(((d * f) * 1000.0).round() / 1000.0);
            v.l(format!("kf {a}.f1 amount 0:0@hold {}:{}@hold {}:{}@hold {}:{}@hold {}:0", k(0.1), v.a(0.8), k(0.45), v.a(0.35), k(0.7), v.a(0.9), k(0.9)));
            v.l(format!("kf {a}.f2 amount 0:0@hold {}:{}@hold {}:{}@hold {}:{}@hold {}:0", k(0.1), v.px(14.0 * v.amt), k(0.3), v.px(4.0 * v.amt), k(0.6), v.px(20.0 * v.amt), k(0.9)));
            v.l(format!("kf {a}.f3 h 0:0@hold {}:{}@hold {}:{}@hold {}:0", k(0.15), v.px(60.0 * v.amt), k(0.5), v.px(25.0 * v.amt), k(0.85)));
        }
        "flash" => {
            let c = v.color.clone();
            let a = v.solid("flash", &c, st, d, "blend=add");
            v.l(format!("kf {a} opacity 0:0 {}:{}@outCubic {}:0", v.n(d * 0.15), v.n(v.amt.min(1.0)), v.n(d)));
        }
        "zoom" => {
            let a = v.adjust("zoom", st, d);
            v.l(format!("fx {a} transform"));
            v.l(format!("fx {a} zoomblur amount=0 type=zoom"));
            let pk = 1.0 + 1.4 * v.amt;
            v.l(format!("kf {a}.f1 scale 0:1,1@inCubic {}:{},{}@outCubic {}:1,1", v.n(d / 2.0), v.n(pk), v.n(pk), v.n(d)));
            v.l(format!("kf {a}.f2 amount 0:0@inCubic {}:{}@outCubic {}:0", v.n(d / 2.0), v.a(0.35), v.n(d)));
        }
        "whip" => {
            let dir = v.take("dir", "left");
            let a = v.adjust("whip", st, d);
            let (horiz, sign) = match dir.as_str() {
                "right" => (true, 1.0),
                "up" => (false, -1.0),
                "down" => (false, 1.0),
                _ => (true, -1.0),
            };
            let span = if horiz { cw } else { ch };
            let k = if horiz { "x" } else { "y" };
            v.l(format!("fx {a} offset"));
            v.l(format!("fx {a} dirblur angle={} length=0", if horiz { 0 } else { 90 }));
            v.l(format!("kf {a}.f1 {k} 0:0@inCubic {}:{}@outCubic {}:{}", v.n(d / 2.0), v.n(sign * span), v.n(d), v.n(sign * span * 2.0)));
            v.l(format!("kf {a}.f2 length 0:0@inCubic {}:{}@outCubic {}:0", v.n(d / 2.0), v.px(160.0 * v.amt), v.n(d)));
        }
        "spin" => {
            let a = v.adjust("spin", st, d);
            v.l(format!("fx {a} transform scale=1.3,1.3"));
            v.l(format!("fx {a} zoomblur amount=0 type=spin"));
            v.l(format!("kf {a}.f1 rot 0:0@inCubic {}:180@outCubic {}:360", v.n(d / 2.0), v.n(d)));
            v.l(format!("kf {a}.f2 amount 0:0@inCubic {}:{}@outCubic {}:0", v.n(d / 2.0), v.a(0.3), v.n(d)));
        }
        "leak" => {
            let a = v.solid("leak", "#000000", st, d, "blend=screen");
            v.l(format!("fx {a} lightleak color={} amount={} speed=1", v.color, v.a(0.9)));
            v.l(format!("kf {a} opacity 0:0@inOutSine {}:1@inOutSine {}:0", v.n(d / 2.0), v.n(d)));
        }
        "filmburn" => {
            let a = v.solid("burn", "#000000", st, d, "blend=screen");
            v.l(format!("fx {a} fractal scale={} complexity=4 type=turbulent speed=3 contrast=1.8 brightness=-0.1", v.px(520.0)));
            v.l(format!("fx {a} colorama palette=fire"));
            v.l(format!("kf {a} opacity 0:0@inQuad {}:{}@outQuad {}:0", v.n(d * 0.45), v.n(v.amt.min(1.0)), v.n(d)));
        }
        "ink" => {
            for t in targets {
                let (s0, d0) = ex.item_span(t).map(|(a, b)| (a, b - a)).unwrap_or((at, d));
                let a = format!("ink_{}_{}", t, v.tag);
                let tr = v.track();
                v.l(format!("solid #ffffff {tr} at={} dur={} as={a}", v.n(s0), v.n(d0)));
                v.l(format!("fx {a} fractal scale={} complexity=6 type=smooth speed=0.4", v.px(280.0)));
                v.l(format!("fx {a} threshold level=1"));
                v.l(format!("fx {a} blur radius={}", v.px(4.0)));
                let r = (at - s0).max(0.0);
                v.l(format!("kf {a}.f2 level {}:1@outQuad {}:-0.02", v.n(r), v.n(r + d)));
                v.l(format!("matte {t} {a} luma"));
            }
        }
        "shatter" => {
            let pattern = v.take("pattern", "glass");
            for t in targets {
                let f = v.f(t);
                let _ = f;
                v.l(format!("fx {t} shatter pattern={pattern} at={} strength={} gravity={} spin=360", v.n(rel(t)), v.px(900.0 * v.amt), v.px(900.0)));
            }
            let a = v.solid("break", "#ffffff", at, 0.25, "blend=add");
            v.l(format!("kf {a} opacity 0:{} 0.25:0@outCubic", v.n(0.7 * v.amt.min(1.0))));
        }
        "disintegrate" => {
            for t in targets {
                let f = v.f(t);
                v.l(format!("fx {t} scatterize amount=0 direction=-25 twist=40 sweep=0.6 grain={}", v.n((2.0 * v.s).max(1.0).round())));
                let r = rel(t);
                v.l(format!("kf {f} amount {}:0@inCubic {}:{}", v.n(r), v.n(r + d), v.px(700.0 * v.amt)));
            }
        }
        "blurreveal" => {
            for t in targets {
                let r = rel(t);
                v.l(format!("anim {t} blurIn dur={}", v.n(d)));
                let f = v.f(t);
                v.l(format!("fx {t} transform"));
                v.l(format!("kf {f} scale {}:1.08,1.08@outCubic {}:1,1", v.n(r), v.n(r + d)));
            }
        }
        // ------------------------------------------------------------------ text
        "neon" => {
            let flick = v.take("flicker", "0") != "0";
            let ts = text_targets(v, targets, 160.0);
            let c = v.color.clone();
            for t in &ts {
                for e in [format!("fill color={}", mix_white(&c, 0.65)), format!("outerglow color={c} size={} opacity=1 spread=0.15", v.px(18.0)), format!("glow radius={} intensity={} threshold=0.2 color={c}", v.px(50.0), v.a(1.2))] {
                    let _ = v.f(t);
                    v.l(format!("fx {t} {e}"));
                }
                if flick {
                    v.l(format!("anim {t} flicker"));
                }
            }
        }
        "chrome" => {
            let ts = text_targets(v, targets, 180.0);
            for t in &ts {
                v.l(format!("fx {t} gradient c1=#ffffff c2=#5d6773 type=linear angle=90 amount=1"));
                let _ = v.f(t);
                v.l(format!("fx {t} bevel depth={} angle=135 intensity=0.9", v.px(6.0)));
                let _ = v.f(t);
                v.l(format!("fx {t} environment amount=0.45 bump={}", v.px(6.0)));
                let _ = v.f(t);
                let f = v.f(t);
                v.l(format!("fx {t} lightsweep angle=-30 width={} intensity={}", v.px(90.0), v.a(1.2)));
                let y = v.n(ch / 2.0);
                v.l(format!("kf {f} center {}:{},{y}@inOutSine {}:{},{y}", v.n(rel(t) + 0.3), v.n(-cw * 0.1), v.n(rel(t) + 0.3 + 1.6), v.n(cw * 1.1)));
                let _ = v.f(t);
                v.l(format!("fx {t} shadow opacity=0.5 distance={} blur={}", v.px(10.0), v.px(22.0)));
            }
        }
        "glitchtext" => {
            let ts = text_targets(v, targets, 150.0);
            for t in &ts {
                v.l(format!("anim {t} decode"));
                let f = v.f(t);
                v.l(format!("fx {t} rgbsplit amount=0"));
                let r = rel(t);
                v.l(format!("kf {f} amount {}:{}@hold {}:0@hold {}:{}@hold {}:0", v.n(r), v.px(10.0 * v.amt), v.n(r + 0.15), v.n(r + 0.5), v.px(6.0 * v.amt), v.n(r + 0.6)));
                let _ = v.f(t);
                v.l(format!("fx {t} displacemap by=noise h={} v=0 scale={} speed=6", v.px(8.0 * v.amt), v.px(30.0)));
            }
        }
        "hologram" => {
            let ts = text_targets(v, targets, 150.0);
            let c = v.color.clone();
            for t in &ts {
                for e in [format!("fill color={c}"), "scanlines spacing=3 opacity=0.45".to_string(), format!("rgbsplit amount={}", v.px(3.0)), format!("glow radius={} intensity={} threshold=0.3 color={c}", v.px(26.0), v.a(0.9)), "noise amount=0.08".to_string()] {
                    let _ = v.f(t);
                    v.l(format!("fx {t} {e}"));
                }
                v.l(format!("expr {t} opacity 'value*(0.82+0.18*noise(time*14))'"));
            }
        }
        "firetext" => {
            let ts = text_targets(v, targets, 170.0);
            for t in &ts {
                v.l(format!("fx {t} fill color=#fff1d0"));
                v.l(format!("fx {t} outerglow color=#ff7a18 size={} opacity=0.9", v.px(26.0)));
                let fl = format!("flames_{}_{}", t, v.tag);
                v.l(format!("dup {t} as={fl}"));
                v.l(format!("fx {fl} clear"));
                v.l(format!("set {fl} blend=add"));
                v.l(format!("fx {fl} fill color=#ff5a00"));
                v.l(format!("fx {fl} turbulence amount={} size={} complexity=3 speed=3", v.px(26.0 * v.amt), v.px(36.0)));
                v.l(format!("fx {fl} dirblur angle=0 length={}", v.px(30.0)));
                v.l(format!("fx {fl} transform anchor=0.5,1 scale=1,1.18"));
                v.l(format!("fx {fl} glow radius={} intensity=1.2 threshold=0.1 color=#ff2a00", v.px(40.0)));
            }
        }
        "liquid" => {
            let ts = text_targets(v, targets, 180.0);
            for t in &ts {
                v.l(format!("fx {t} turbulence amount={} size={} complexity=2 speed=0.6", v.px(28.0 * v.amt), v.px(90.0)));
                v.l(format!("fx {t} blobbylize softness={} cutAway=0.42 light=1.1 refraction={}", v.px(7.0), v.px(10.0)));
            }
        }
        "scribble" => {
            let ts = text_targets(v, targets, 200.0);
            let c = v.color.clone();
            for t in &ts {
                let f = v.f(t);
                v.l(format!("fx {t} scribble color={c} width={} spacing={} wiggle={} speed=6 end=0 paint=replace", v.px(5.0), v.px(9.0), v.px(3.0)));
                let r = rel(t);
                v.l(format!("kf {f} end {}:0@inOutSine {}:100", v.n(r), v.n(r + d.min(1.4))));
            }
        }
        "title3d" => {
            let txt = v.p.remove("text").ok_or_else(|| anyhow!("vfx title3d text='...'"))?;
            let (s0, d0) = (at, d);
            let floor = v.alias("floor");
            let title = v.alias("title");
            let (t1, t2) = (v.track(), v.track());
            v.l(format!("solid #07080c V{} at={} dur={}", t1.trim_start_matches('V'), v.n(s0), v.n(d0)));
            v.l(format!("solid #1b1f29 {t2} w={} h={} 3d=1 rx=90 pos={},{} at={} dur={} as={floor}", v.n(cw * 2.2), v.n(cw * 2.2), v.n(cw / 2.0), v.n(ch * 0.76), v.n(s0), v.n(d0)));
            let t3 = v.track();
            let font = v.font.clone().map(|f| format!(" font={}", q(&f))).unwrap_or_default();
            v.l(format!("text {} {t3} at={} dur={} size={} weight=900{font} 3d=1 extrude={} castShadows=on color={} as={title}", q(&txt), v.n(s0), v.n(d0), v.px(220.0), v.px(50.0), v.color));
            v.l(format!("anim {title} rangeIn"));
            v.l(format!("fx {title} lightsweep width={} intensity=1.2", v.px(80.0)));
            v.l(format!("kf {title}.f1 center 0.8:{},{} 2.4:{},{}@inOutSine", v.n(cw * 0.15), v.n(ch / 2.0), v.n(cw * 0.86), v.n(ch / 2.0)));
            let t4 = v.track();
            v.l(format!("light {t4} rig=studio at={} dur={}", v.n(s0), v.n(d0)));
            let t5 = v.track();
            v.l(format!("camera {t5} at={} dur={} move=orbit amount=25", v.n(s0), v.n(d0)));
        }
        // ------------------------------------------------------------------ looks
        "film" => {
            let bars = v.take("bars", "0") != "0";
            let mut fx = vec![format!("halation threshold=0.72 radius={} amount={}", v.px(18.0), v.a(0.4)), format!("filmcurve contrast={}", v.a(0.25)), "softclip".to_string(), format!("noise amount={} size=1.2", v.a(0.05)), format!("vignette amount={}", v.a(0.35))];
            if bars {
                fx.push("letterbox ratio=2.39".into());
            }
            look(v, targets, "film", &fx);
        }
        "vhs" => {
            let fx = [format!("rgbsplit amount={}", v.px(4.0 * v.amt)), format!("wave amp={} length={} speed=2 dir=h", v.px(2.0 * v.amt), v.px(400.0)), format!("blur radius={} dir=h", v.px(1.5)), "saturation amount=1.25".to_string(), "scanlines spacing=3 opacity=0.2".to_string(), format!("noise amount={}", v.a(0.12))];
            look(v, targets, "vhs", &fx);
        }
        "crt" => {
            let fx = [format!("bulge amount={} radius=0.9", v.a(0.12)), "scanlines spacing=4 opacity=0.35".to_string(), format!("rgbsplit amount={}", v.px(2.0)), format!("glow radius={} intensity=0.5", v.px(12.0)), "vignette amount=0.6".to_string()];
            look(v, targets, "crt", &fx);
        }
        "dreamy" => {
            let fx = [format!("glow radius={} intensity={} threshold=0.45", v.px(60.0), v.a(0.5)), format!("exposure stops={}", v.a(0.12)), "saturation amount=1.1".to_string(), format!("lightleak amount={}", v.a(0.3))];
            look(v, targets, "dreamy", &fx);
        }
        "cyberpunk" => {
            let fx = [format!("duotone dark=#16002e light=#00e5ff amount={}", v.a(0.45)), format!("glow radius={} intensity={} threshold=0.55 color=#ff2bd6", v.px(30.0), v.a(0.6)), format!("rgbsplit amount={}", v.px(2.0)), "vignette amount=0.4".to_string()];
            look(v, targets, "cyber", &fx);
        }
        "noir" => {
            let fx = ["blackandwhite".to_string(), "curves master='0,0 0.25,0.17 0.75,0.86 1,1'".to_string(), format!("vignette amount={}", v.a(0.55)), format!("noise amount={}", v.a(0.07))];
            look(v, targets, "noir", &fx);
        }
        "comic" => {
            let fx = ["cartoon".to_string(), format!("halftone size={} amount={}", v.px(6.0), v.a(0.3))];
            look(v, targets, "comic", &fx);
        }
        "thermal" => {
            look(v, targets, "thermal", &[format!("colorama palette=thermal amount={}", v.n(v.amt.min(1.0)))]);
        }
        "nightvision" => {
            let fx = ["blackandwhite".to_string(), "tint black=#001400 white=#8cff7a".to_string(), format!("noise amount={}", v.a(0.18)), "scanlines spacing=3 opacity=0.15".to_string(), "vignette amount=0.75 size=0.5".to_string()];
            look(v, targets, "nightvision", &fx);
        }
        "xray" => {
            let fx = ["invert".to_string(), "blackandwhite".to_string(), "tint black=#00040e white=#cfeaff".to_string(), format!("glow radius={} intensity={}", v.px(20.0), v.a(0.6))];
            look(v, targets, "xray", &fx);
        }
        "duotone" => {
            let fx = [format!("duotone dark={} light={} amount={}", v.color2, v.color, v.n(v.amt.min(1.0))), "noise amount=0.04".to_string()];
            look(v, targets, "duotone", &fx);
        }
        "print" => {
            let fx = [format!("halftone size={} mono=false amount={}", v.px(7.0), v.a(0.45)), "posterize levels=5".to_string(), format!("noise amount={}", v.a(0.08))];
            look(v, targets, "print", &fx);
        }
        "kaleidoscope" => {
            let layers = look(v, targets, "kaleido", &["kaleido segments=8".to_string(), "hue".to_string()]);
            for l in layers {
                let n = v.fx.get(&l).copied().unwrap_or(2);
                let r = if l.starts_with("kaleido_") { 0.0 } else { rel(&l) };
                v.l(format!("kf {l}.f{} angle {}:0@linear {}:{}", n - 1, v.n(r), v.n(r + d), v.n(90.0 * v.amt)));
                v.l(format!("kf {l}.f{n} shift {}:0@linear {}:{}", v.n(r), v.n(r + d), v.n(120.0 * v.amt)));
            }
        }
        "shake" => {
            let a = v.adjust("shake", at, d);
            v.l(format!("fx {a} transform scale=1.06,1.06"));
            v.l(format!("expr {a}.f1 offset 'wiggle(8,{})'", v.px(14.0 * v.amt)));
            v.l(format!("expr {a}.f1 rot 'wiggle(6,{})'", v.n(1.0 * v.amt)));
        }
        "spotlight" => {
            let (x, y, w, h) = (v.take("x", "0.5"), v.take("y", "0.45"), v.take("w", "0.4"), v.take("h", "0.55"));
            let a = v.adjust("spot", at, d);
            v.l(format!("mask {a} ellipse x={x} y={y} w={w} h={h} feather={} invert", v.px(220.0)));
            v.l(format!("fx {a} exposure stops={}", v.n(-1.6 * v.amt)));
            v.l(format!("fx {a} saturation amount=0.7"));
        }
        "glasscard" => {
            let (x, y, w, h) = (v.take("x", "0.5"), v.take("y", "0.5"), v.take("w", "0.46"), v.take("h", "0.42"));
            let (xf, yf, wf, hf): (f64, f64, f64, f64) = (x.parse()?, y.parse()?, w.parse()?, h.parse()?);
            let a = v.adjust("glass", at, d);
            v.l(format!("mask {a} rect x={x} y={y} w={w} h={h} radius={}", v.px(32.0)));
            v.l(format!("fx {a} blur radius={}", v.px(30.0 * v.amt)));
            v.l(format!("fx {a} exposure stops=0.25"));
            v.l(format!("fx {a} saturation amount=1.2"));
            let card = v.alias("card");
            let tr = v.track();
            v.l(format!("shape rect {tr} w={} h={} radius={} fill=#ffffff18 stroke=#ffffff66 strokeW={} pos={},{} at={} dur={} as={card}", v.n(cw * wf), v.n(ch * hf), v.px(32.0), v.px(2.0), v.n(cw * xf), v.n(ch * yf), v.n(at), v.n(d)));
            v.l(format!("fx {card} shadow opacity=0.25 distance={} blur={}", v.px(20.0), v.px(40.0)));
        }
        // ------------------------------------------------------------------ elements
        "meshgradient" => {
            let c = v.color.clone();
            let a = v.solid("mesh", &c, at, d, "");
            v.l(format!("fx {a} fractal scale={} complexity=2 contrast=1.2 speed={} type=smooth c1={} c2={}", v.px(700.0), v.a(0.12), v.color2, c));
            v.l(format!("fx {a} blur radius={}", v.px(40.0)));
            v.l(format!("fx {a} noise amount=0.03"));
        }
        "retrogrid" => {
            let c = v.color.clone();
            let sky = v.solid("sky", "#12002b", at, d, "");
            v.l(format!("fx {sky} gradient c1=#12002b c2={c} type=linear angle=90 amount=1"));
            let sun = v.alias("sun");
            let tr = v.track();
            v.l(format!("shape ellipse {tr} w={} h={} fill=#ffd319 pos={},{} at={} dur={} as={sun}", v.px(460.0), v.px(460.0), v.n(cw / 2.0), v.n(ch * 0.46), v.n(at), v.n(d)));
            v.l(format!("fx {sun} gradient c1=#ffd319 c2={c} type=linear angle=90 amount=1"));
            v.l(format!("fx {sun} glow radius={} intensity=0.9 threshold=0.2", v.px(40.0)));
            let floor = v.alias("grid");
            let tr2 = v.track();
            v.l(format!("solid #12002b {tr2} w={} h={} 3d=1 rx=80 pos={},{} at={} dur={} as={floor}", v.n(cw * 4.0), v.n(cw * 4.0), v.n(cw / 2.0), v.n(ch * 1.02), v.n(at), v.n(d)));
            let sp = 80.0 * v.s;
            v.l(format!("fx {floor} grid spacing={} width={} color={c}", v.n(sp), v.px(3.0)));
            v.l(format!("kf {floor}.f1 offset 0:0,0@linear {}:0,{}", v.n(d), v.n(sp * (d * 2.0).round().max(1.0))));
            v.l(format!("fx {floor} glow radius={} intensity=1 threshold=0.2", v.px(14.0)));
        }
        "starfield" => {
            let a = v.solid("stars", "#000000", at, d, "");
            v.l(format!("fx {a} starburst amount=500 speed={} streak=0.15 size={}", v.a(0.3), v.px(2.5)));
        }
        "hyperspace" => {
            let a = v.solid("warp", "#000000", at, d, "");
            v.l(format!("fx {a} starburst amount=900 speed={} streak=1 size={}", v.a(1.6), v.px(3.0)));
            v.l(format!("fx {a} glow radius={} intensity=0.8", v.px(18.0)));
        }
        "embers" => {
            let c = v.color.clone();
            let a = v.solid("embers", "#000000", at, d, "blend=screen");
            v.l(format!(
                "fx {a} particles pos={},{} radiusX={} rate={} life=5 velocity={} direction=0 spread=30 gravity={} wind={} type=spark size={} endSize=0 color={c} endColor=#ff3d00 paint=replace",
                v.n(cw / 2.0), v.n(ch + 20.0), v.n(cw / 2.0), v.a(40.0), v.px(110.0), v.px(-25.0), v.px(15.0), v.px(6.0)
            ));
            v.l(format!("fx {a} glow radius={} intensity=0.9 threshold=0.2", v.px(12.0)));
        }
        "bokeh" => {
            let a = v.solid("bokeh", "#000000", at, d, "blend=screen");
            v.l(format!(
                "fx {a} particles pos={},{} radiusX={} radiusY={} rate={} life=8 velocity={} spread=360 gravity=0 type=disc size={} sizeRandom=0.6 opacity=0.35 fadeIn=1 fadeOut=2 color={} endColor={} paint=replace",
                v.n(cw / 2.0), v.n(ch / 2.0), v.n(cw / 2.0), v.n(ch / 2.0), v.a(4.0), v.px(20.0), v.px(80.0), v.color, v.color2
            ));
            v.l(format!("fx {a} blur radius={}", v.px(6.0)));
        }
        "snow" => {
            let a = v.adjust("snow", at, d);
            v.l(format!("fx {a} snowfall amount={}", v.a(300.0)));
        }
        "rain" => {
            let a = v.adjust("rain", at, d);
            v.l(format!("fx {a} rainfall amount={}", v.a(600.0)));
        }
        "godrays" => {
            let (x, y) = (v.take("x", &fmt_num((cw * 0.5).round())), v.take("y", &fmt_num((ch * 0.2).round())));
            look(v, targets, "rays", &[format!("lightrays center={x},{y} intensity={}", v.a(1.0))]);
        }
        "orb" => {
            let c = v.color.clone();
            let size: f64 = v.take("size", "0.35").parse()?;
            let a = v.solid("orb", "#000000", at, d, "blend=add");
            v.l(format!("fx {a} fractal scale={} complexity=5 type=turbulent speed=1.2 c1=#000000 c2={c}", v.px(140.0)));
            v.l(format!("mask {a} ellipse x=0.5 y=0.5 w={} h={} feather={}", v.n(size * ch / cw), v.n(size), v.px(60.0)));
            v.l(format!("fx {a} glow radius={} intensity={} color={c}", v.px(40.0), v.a(1.2)));
            v.l(format!("fx {a} radiowaves frequency=0.8 speed={} width={} color={c}", v.px(220.0), v.px(3.0)));
        }
        "lightning" => {
            let c = v.color.clone();
            let x = v.take("x", &fmt_num((cw * 0.5).round()));
            let a = v.solid("bolt", "#000000", at, d, "blend=add");
            v.l(format!("fx {a} lightning from={x},0 to={x},{} glow={} color={c}", v.n(ch * 0.92), v.px(24.0)));
            let f = v.adjust("strike", at, d);
            v.l(format!("fx {f} exposure stops=0"));
            v.l(format!("kf {f}.f1 stops 0:0 0.05:{}@outCubic 0.3:0", v.a(1.2)));
        }
        "visualizer" => {
            let layer = v.p.remove("layer").or_else(|| v.p.remove("audio")).ok_or_else(|| anyhow!("vfx visualizer layer=<audio clip or media>"))?;
            let logo = v.p.remove("logo");
            let a = v.solid("viz", "#000000", at, d, "");
            v.l(format!(
                "fx {a} audiospectrum audio={layer} shape=circle radius={} height={} bands=72 thickness={} color={} color2={} side=a paint=replace",
                v.px(230.0), v.px(170.0 * v.amt), v.px(7.0), v.color, v.color2
            ));
            v.l(format!("fx {a} audiowaveform audio={layer} start={},{} end={},{} height={} thickness={} color={} paint=over", v.n(cw * 0.2), v.n(ch * 0.88), v.n(cw * 0.8), v.n(ch * 0.88), v.px(60.0), v.px(3.0), v.color2));
            v.l(format!("fx {a} glow radius={} intensity=0.8 threshold=0.2", v.px(18.0)));
            if let Some(lg) = logo {
                let amp = v.alias("amp");
                v.l(format!("audiokeys {layer} bands=3 as={amp}"));
                v.l(format!("link {lg} scale to={amp}.f4 mult={} add=1", v.n(0.004 * v.amt)));
            }
        }
        "hud" => {
            let c = v.color.clone();
            let a = v.solid("hud", "#000000", at, d, "blend=screen");
            v.l(format!("fx {a} grid spacing={} width=1 color={c}33", v.px(60.0)));
            v.l(format!("fx {a} circle radius={} thickness={} color={c}", v.px(260.0), v.px(3.0)));
            v.l(format!("fx {a} circle radius={} thickness={} color={c}", v.px(300.0), v.px(1.0)));
            v.l(format!("fx {a} radiowaves frequency=0.6 speed={} width={} life=3 color={c}", v.px(200.0), v.px(2.0)));
            v.l(format!("fx {a} glow radius={} intensity=0.8 threshold=0.2 color={c}", v.px(14.0)));
        }
        "speedlines" => {
            let a = v.solid("speed", "#ffffff", at, d, "blend=add");
            v.l(format!("fx {a} fractal scale={} complexity=3 contrast=2 speed=4", v.px(20.0)));
            v.l(format!("fx {a} dirblur angle=90 length={}", v.px(600.0)));
            v.l("fx {a} threshold level=0.6".replace("{a}", &a));
            v.l(format!("fx {a} polar mode=topolar"));
            v.l(format!("fx {a} unmult"));
            v.l(format!("mask {a} ellipse x=0.5 y=0.5 w=0.45 h=0.6 feather={} invert", v.px(160.0)));
            v.l(format!("set {a} opacity={}", v.n((0.8 * v.amt).min(1.0))));
        }
        "liquidbg" => {
            let a = v.solid("liquid", "#808080", at, d, "");
            v.l(format!("fx {a} fractal scale={} complexity=3 speed={} c1=#000000 c2=#ffffff", v.px(320.0), v.a(0.3)));
            v.l(format!("fx {a} blobbylize softness={} cutAway=0.45 light=1.2", v.px(10.0)));
            v.l(format!("fx {a} tint black={} white={}", v.color2, v.color));
        }
        "caustics" => {
            look(v, targets, "caustics", &[format!("caustics color={} height={}", v.color, v.a(0.6))]);
        }
        "parallax" => {
            let ids = targets.join(",");
            v.l(format!("set {ids} 3d=1"));
            let t = v.track();
            v.l(format!("camera {t} at={} dur={} move=pushin amount={}", v.n(at), v.n(d), v.n(250.0 * v.amt)));
        }
        other => bail!("vfx {other} has no build"),
    }
    Ok(())
}

/// A hex color mixed toward white (`k` = 0..1).
fn mix_white(c: &str, k: f64) -> String {
    match crate::model::value::Color::parse(c) {
        Ok(col) => {
            let m = |v: f32| ((v as f64 + (1.0 - v as f64) * k).clamp(0.0, 1.0) * 255.0).round() as u8;
            format!("#{:02x}{:02x}{:02x}", m(col.r), m(col.g), m(col.b))
        }
        Err(_) => "#ffffff".into(),
    }
}
