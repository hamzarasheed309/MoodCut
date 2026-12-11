//! The MoodCut project document. Serialized as JSON in `.mcut` files.
//!
//! Design: Premiere-style comps (sequences) with tracks and items, where every
//! item is also an After-Effects-style layer with an animatable property bag
//! (`props`), effects, masks, shapes, text animators, transitions, parenting
//! and track mattes. Property names/defaults live in `schema.rs`.

use super::anim::Anim;
use super::value::{Color, Val};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Props = BTreeMap<String, Anim>;

pub const FORMAT_VERSION: u32 = 1;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)]
    pub v: u32,
    pub name: String,
    pub main: String,
    #[serde(default)]
    pub media: Vec<Media>,
    #[serde(default)]
    pub comps: Vec<Comp>,
    /// Item id counter (shared by all item kinds).
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub mseq: u64,
    #[serde(default)]
    pub cseq: u64,
    /// Cached analysis results keyed by "<media>:<kind>".
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub analysis: BTreeMap<String, serde_json::Value>,
    /// Shared (linked) grades: name -> color effects rendered after the own
    /// effects of every clip linked with `grade apply` (Resolve's group grade).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub grades: BTreeMap<String, Vec<Effect>>,
    /// Reference stills for matching and split views (`still save`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stills: BTreeMap<String, Still>,
    /// 3D camera solves (`camtrack`), keyed by the camera layer they drive.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub camsolves: BTreeMap<String, CamSolve>,
    /// Brand kit used as the default look of titles, captions, shapes and HTML graphics.
    #[serde(default, skip_serializing_if = "Brand::is_empty")]
    pub brand: Brand,
    /// Warp Stabilizer analyses (`stabilize`), keyed by the `key` of the `warpstab` effects that use them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stabs: BTreeMap<String, Stab>,
    /// Audio analyses (spectrum, levels, waveform) keyed by media id, for the audio
    /// spectrum and waveform effects and `audiokeys` (Convert Audio to Keyframes).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub audio: BTreeMap<String, AudioFeat>,
}

/// A media file's sound, measured for audio-reactive motion graphics.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AudioFeat {
    /// Frames per second of `spec` and `level`.
    pub fps: f64,
    /// Spectrum bands per frame (log-spaced 30 Hz - 16 kHz).
    pub bands: u32,
    /// frames x bands, 0..255 = -60..0 dB.
    #[serde(with = "b64")]
    pub spec: Vec<u8>,
    /// frames x 2 (left, right) peak level, 0..255 = -60..0 dB.
    #[serde(with = "b64")]
    pub level: Vec<u8>,
    /// Waveform envelope pairs per second.
    pub wrate: f64,
    /// (min, max) pairs of the mono mix, 128 = silence.
    #[serde(with = "b64")]
    pub wave: Vec<u8>,
}

impl AudioFeat {
    pub fn frames(&self) -> usize {
        if self.bands == 0 {
            0
        } else {
            self.spec.len() / self.bands as usize
        }
    }
    /// Spectrum at source time `t` averaged over `avg` seconds, 0..1 per band.
    pub fn spectrum(&self, t: f64, avg: f64) -> Vec<f32> {
        let nb = self.bands as usize;
        let n = self.frames();
        if n == 0 {
            return vec![0.0; nb];
        }
        let span = ((avg * self.fps).round() as i64).max(1);
        let f0 = (t * self.fps).round() as i64 - span / 2;
        let mut out = vec![0.0f32; nb];
        let mut cnt = 0.0;
        for f in f0..f0 + span {
            if f < 0 || f as usize >= n {
                continue;
            }
            let row = &self.spec[f as usize * nb..(f as usize + 1) * nb];
            for (o, v) in out.iter_mut().zip(row) {
                *o += *v as f32 / 255.0;
            }
            cnt += 1.0;
        }
        if cnt > 0.0 {
            out.iter_mut().for_each(|v| *v /= cnt);
        }
        out
    }
    /// Peak level (left, right) at source time `t`, 0..1 (= -60..0 dB).
    pub fn level_at(&self, t: f64) -> (f32, f32) {
        let n = self.level.len() / 2;
        if n == 0 {
            return (0.0, 0.0);
        }
        let f = ((t * self.fps).round() as i64).clamp(0, n as i64 - 1) as usize;
        (self.level[f * 2] as f32 / 255.0, self.level[f * 2 + 1] as f32 / 255.0)
    }
    /// The waveform envelope from source time `t0` for `span` seconds in `n` (min, max) pairs, -1..1.
    pub fn waveform(&self, t0: f64, span: f64, n: usize) -> Vec<(f32, f32)> {
        let m = self.wave.len() / 2;
        (0..n)
            .map(|i| {
                let a = t0 + span * i as f64 / n as f64;
                let b = t0 + span * (i + 1) as f64 / n as f64;
                let (ia, ib) = ((a * self.wrate).floor() as i64, ((b * self.wrate).ceil() as i64).max((a * self.wrate).floor() as i64 + 1));
                let (mut lo, mut hi) = (0.0f32, 0.0f32);
                for k in ia..ib {
                    if k < 0 || k as usize >= m {
                        continue;
                    }
                    lo = lo.min((self.wave[k as usize * 2] as f32 - 128.0) / 127.0);
                    hi = hi.max((self.wave[k as usize * 2 + 1] as f32 - 128.0) / 127.0);
                }
                (lo, hi)
            })
            .collect()
    }
}

/// Byte arrays as base64 text in project files.
pub mod b64 {
    use serde::{Deserialize, Deserializer, Serializer};
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    pub fn encode(d: &[u8]) -> String {
        let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
        for c in d.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for (i, sh) in [18, 12, 6, 0].iter().enumerate() {
                if i <= c.len() {
                    s.push(T[(n >> sh & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }
    pub fn decode(s: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len() * 3 / 4);
        let (mut acc, mut bits) = (0u32, 0u32);
        for ch in s.bytes() {
            let v = match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            acc = acc << 6 | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits & 255) as u8);
            }
        }
        out
    }
    pub fn serialize<S: Serializer>(d: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(d))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        Ok(decode(&String::deserialize(d)?))
    }
}

/// A Warp Stabilizer analysis: the camera's motion from each frame to the next
/// over a stretch of one media file, in isotropic fractions of the frame width.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Stab {
    pub media: String,
    /// Source time of the first analyzed frame (seconds) and the analysis rate.
    pub t0: f64,
    pub fps: f64,
    /// Size of the analyzed frames (px).
    pub w: u32,
    pub h: u32,
    /// Per frame from the second: the similarity from the previous frame [a, b, tx, ty]
    /// (x' = a x - b y + tx, y' = b x + a y + ty).
    pub sim: Vec<[f32; 4]>,
    /// Per frame from the second: the homography from the previous frame (row-major, h22 = 1).
    pub hom: Vec<[f32; 8]>,
    /// Per frame from the second: the share of features that agreed (0..1).
    pub conf: Vec<f32>,
}

/// Brand kit: the fonts and colors new titles, captions, shapes and graphics use unless told otherwise,
/// so a whole video shares one consistent design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Brand {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Title weight (100-900 or bold, black...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
    /// Main brand color: cards, bars, backgrounds of graphics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    /// Highlight color: accents, lines, the active caption word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Text color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Dark color for backgrounds and text boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

impl Brand {
    pub fn is_empty(&self) -> bool {
        *self == Brand::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    Svg,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Media {
    pub id: String,
    pub path: String,
    pub name: String,
    pub kind: MediaKind,
    #[serde(default)]
    pub dur: f64,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub has_video: bool,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub alpha: bool,
    #[serde(default)]
    pub channels: u32,
    #[serde(default)]
    pub rate: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub codec: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime: u64,
    /// HTML source when this media is a rendered motion graphic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gfx: Option<crate::gfx::Gfx>,
    /// Free-form tags for organizing large libraries (`tag m3 broll drone`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// A short description (what's in the shot), written by a person or the AI.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Video transfer/primaries from ffprobe ("arib-std-b67/bt2020"), for `input=auto`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

impl Marker {
    pub fn new(t: f64, name: impl Into<String>) -> Marker {
        Marker { t, name: name.into(), color: None, dur: 0.0, note: String::new() }
    }
}

impl Media {
    pub fn is_visual(&self) -> bool {
        matches!(self.kind, MediaKind::Video | MediaKind::Image | MediaKind::Svg)
    }
    pub fn is_still(&self) -> bool {
        matches!(self.kind, MediaKind::Image | MediaKind::Svg)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub t: f64,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Span markers (Premiere marker duration), seconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dur: f64,
    /// Marker comment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Master {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub vol: f64,
    /// Target integrated loudness (LUFS) applied with loudnorm on export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lufs: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub limiter: bool,
    /// Limit true (inter-sample) peaks, oversampling 4x (-1 dBTP delivery).
    #[serde(default, skip_serializing_if = "is_false")]
    pub truepeak: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub afx: Vec<Effect>,
    /// Last audio effect number used, so ids are never reused.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub afx_seq: u32,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comp {
    pub id: String,
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    /// Explicit duration. None = end of last item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dur: Option<f64>,
    #[serde(default = "default_bg")]
    pub bg: Color,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub master: Master,
    /// Motion blur shutter angle in degrees (for layers with mblur on).
    #[serde(default = "default_shutter")]
    pub shutter: f64,
    /// Work area / sequence in-out (seconds): default range for lift, extract and `render range=work`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<(f64, f64)>,
    /// Audio submix buses (B1, B2, ...): tracks route to them with `out=` or sends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<Bus>,
    /// An After Effects comp: every visual layer on its own track, new layers on top.
    #[serde(default, skip_serializing_if = "is_false")]
    pub layers: bool,
    /// Essential Properties (After Effects' Essential Graphics panel): properties of
    /// layers inside this comp, published so every nested instance sets its own value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exposed: Vec<Exposed>,
}

/// One Essential Property: `item`'s `prop` (or a parameter of its effect, shape, mask
/// or text animator `sub`, like f2 or s1; or `text` for a text layer's words), shown on
/// nested instances as `name`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Exposed {
    pub name: String,
    pub item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    pub prop: String,
}

impl Exposed {
    /// The key a nested instance stores its value under (`@Title`).
    pub fn key(&self) -> String {
        format!("@{}", self.name)
    }
}

/// A send from a track or bus to a bus (a shared reverb, parallel compression).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AuxSend {
    pub to: String,
    /// Send level in dB.
    pub db: f64,
    /// Tap before the fader (track volume and pan) instead of after.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pre: bool,
}

/// An audio submix bus: volume, pan, effects, automation, and its own output.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Bus {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub vol: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub afx: Vec<Effect>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub afx_seq: u32,
    /// Another bus this one feeds (None: the master).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<AuxSend>,
    /// Automation over comp time: "vol" (dB) and "pan" (-1..1).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auto: BTreeMap<String, crate::model::anim::Anim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<Duck>,
}

fn default_bg() -> Color {
    Color::BLACK
}
fn default_shutter() -> f64 {
    180.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Duck {
    /// Track id whose signal triggers ducking (e.g. the voice-over track).
    pub by: String,
    /// Gain reduction in dB (negative).
    pub amount: f64,
    #[serde(default = "default_attack")]
    pub attack: f64,
    #[serde(default = "default_release")]
    pub release: f64,
}
fn default_attack() -> f64 {
    20.0
}
fn default_release() -> f64 {
    400.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// Track gain in dB.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub vol: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<Duck>,
    /// Audio effects applied to the whole track bus.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub afx: Vec<Effect>,
    /// Last audio effect number used, so ids are never reused.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub afx_seq: u32,
    /// Audio output: a bus id (None: the master).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<AuxSend>,
    /// Automation over comp time: "vol" (dB) and "pan" (-1..1).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auto: BTreeMap<String, crate::model::anim::Anim>,
}

impl Track {
    pub fn new(id: &str, kind: TrackKind) -> Track {
        Track {
            id: id.to_string(),
            kind,
            name: None,
            items: vec![],
            hidden: false,
            locked: false,
            muted: false,
            solo: false,
            vol: 0.0,
            pan: 0.0,
            duck: None,
            afx: vec![],
            afx_seq: 0,
            out: None,
            sends: vec![],
            auto: BTreeMap::new(),
        }
    }

    pub fn index(&self) -> usize {
        self.id[1..].parse().unwrap_or(0)
    }

    pub fn end(&self) -> f64 {
        self.items.iter().map(|i| i.end()).fold(0.0, f64::max)
    }

    pub fn sort(&mut self) {
        self.items.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// Items overlapping [a, b) excluding `except`.
    pub fn overlapping(&self, a: f64, b: f64, except: Option<&str>) -> Vec<&Item> {
        const EPS: f64 = 1e-4;
        self.items
            .iter()
            .filter(|i| Some(i.id.as_str()) != except)
            .filter(|i| i.start < b - EPS && i.end() > a + EPS)
            .collect()
    }

    pub fn is_free(&self, a: f64, b: f64, except: Option<&str>) -> bool {
        self.overlapping(a, b, except).is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// Media clip (video, audio, image or svg).
    Clip,
    Text,
    Shape,
    Solid,
    /// Adjustment layer: its effects apply to everything below it.
    Adjust,
    /// Nested composition (precomp).
    Comp,
    /// Null object: invisible, used as a parent or control layer.
    Null,
    /// Camera: views the comp's 3D layers (the topmost active camera wins).
    Camera,
    /// Light: lights the comp's 3D layers (parallel, spot, point or ambient).
    Light,
}

impl ItemKind {
    pub fn prefix(&self) -> &'static str {
        match self {
            ItemKind::Clip => "c",
            ItemKind::Text => "t",
            ItemKind::Shape => "g",
            ItemKind::Solid => "o",
            ItemKind::Adjust => "j",
            ItemKind::Comp => "n",
            ItemKind::Null => "l",
            ItemKind::Camera => "k",
            ItemKind::Light => "i",
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            ItemKind::Clip => "clip",
            ItemKind::Text => "text",
            ItemKind::Shape => "shape",
            ItemKind::Solid => "solid",
            ItemKind::Adjust => "adjust",
            ItemKind::Comp => "comp",
            ItemKind::Null => "null",
            ItemKind::Camera => "camera",
            ItemKind::Light => "light",
        }
    }

    /// Layers that are never drawn (they only drive other layers).
    pub fn is_invisible(&self) -> bool {
        matches!(self, ItemKind::Null | ItemKind::Camera | ItemKind::Light)
    }
}

/// A generic sub-object (effect, mask, shape, text animator).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Effect {
    pub id: String,
    pub kind: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub on: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: Props,
}

pub type Mask = Effect;
pub type Shape = Effect;
pub type Animator = Effect;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transition {
    pub kind: String,
    pub dur: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, Val>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatteMode {
    Alpha,
    AlphaInv,
    Luma,
    LumaInv,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Matte {
    pub src: String,
    pub mode: MatteMode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Media id (Clip) or comp id (Comp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// Timeline start (seconds).
    pub start: f64,
    /// Timeline duration (seconds).
    pub dur: f64,
    /// Source in-point (seconds) for Clip/Comp items.
    #[serde(default, rename = "in", skip_serializing_if = "is_zero")]
    pub src_in: f64,
    /// Text content (Text items). Supports `{expr}` placeholders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: Props,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub afx: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<Mask>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anims: Vec<Animator>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tin: Option<Transition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tout: Option<Transition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    /// Per-item sub-object id counter (fx/masks/shapes/anims).
    #[serde(default, skip_serializing_if = "is_zero_u")]
    pub sub: u32,
    /// Linked shared grade (a key of `Project::grades`), rendered after the
    /// clip's own effects (Resolve's post-clip group grade).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// Linked shared grade rendered before the clip's own effects (pre-clip group).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pregrade: Option<String>,
    /// Saved versions of the clip's color effects (Resolve local versions).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versions: BTreeMap<String, Vec<Effect>>,
}

/// A reference frame: the layer and time it was taken from, its grade then,
/// and its measurements (for `match ... to=still:<name>`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Still {
    pub item: String,
    pub t: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<Effect>,
    #[serde(default)]
    pub stats: serde_json::Value,
}

/// A 3D camera solve (`camtrack`): the tracked clip, the analysis options
/// that reproduce it (cached by them), the ground plane and the layers placed
/// on its track points (re-placed when the ground changes).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CamSolve {
    pub clip: String,
    pub media: String,
    pub opts: BTreeMap<String, String>,
    /// Ground plane in solve space: rotation (row-major 3x3) then origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<Vec<f64>>,
    /// World units per solve unit (default: the camera's zoom).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached: Vec<Attached>,
}

/// A layer placed on solved track points.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Attached {
    pub item: String,
    /// Point numbers (1-based, as `p12`).
    pub pts: Vec<usize>,
    /// plane | camera | ground
    pub face: String,
    /// Size multiplier on the layer's natural size.
    pub size: f64,
}

fn is_zero_u(v: &u32) -> bool {
    *v == 0
}

impl Item {
    pub fn new(id: String, kind: ItemKind, start: f64, dur: f64) -> Item {
        Item {
            id,
            kind,
            name: None,
            src: None,
            start,
            dur,
            src_in: 0.0,
            text: None,
            props: Props::new(),
            fx: vec![],
            afx: vec![],
            masks: vec![],
            shapes: vec![],
            anims: vec![],
            tin: None,
            tout: None,
            parent: None,
            matte: None,
            off: false,
            sub: 0,
            grade: None,
            pregrade: None,
            versions: BTreeMap::new(),
        }
    }

    pub fn end(&self) -> f64 {
        self.start + self.dur
    }

    pub fn contains(&self, t: f64) -> bool {
        t >= self.start - 1e-9 && t < self.end() - 1e-9
    }

    pub fn label(&self) -> String {
        match &self.name {
            Some(n) => format!("{}({})", self.id, n),
            None => self.id.clone(),
        }
    }

    /// A new sub-object id. Each kind counts on its own (m1, m2 for masks;
    /// f1, f2 for effects), as After Effects numbers Mask 1, Mask 2, so a
    /// script can name the masks it just made without reading replies.
    pub fn next_sub(&mut self, prefix: &str) -> String {
        let all = || self.fx.iter().chain(&self.afx).chain(&self.masks).chain(&self.shapes).chain(&self.anims);
        let mut n = all().filter_map(|e| e.id.strip_prefix(prefix).and_then(|d| d.parse::<u32>().ok())).max().unwrap_or(0);
        loop {
            n += 1;
            let id = format!("{prefix}{n}");
            if !all().any(|e| e.id == id) {
                self.sub = self.sub.max(n);
                return id;
            }
        }
    }

    pub fn speed(&self) -> f64 {
        match self.props.get("speed") {
            Some(a) => {
                let s = a.v.num();
                if s.abs() < 1e-6 {
                    1.0
                } else {
                    s.abs()
                }
            }
            None => 1.0,
        }
    }

    pub fn reversed(&self) -> bool {
        self.props.get("reverse").map(|a| a.v.bool()).unwrap_or(false)
    }

    /// All sub-object lists, mutable, with their id prefixes.
    pub fn sub_lists_mut(&mut self) -> [(&'static str, &mut Vec<Effect>); 5] {
        [("f", &mut self.fx), ("a", &mut self.afx), ("m", &mut self.masks), ("s", &mut self.shapes), ("x", &mut self.anims)]
    }
}

impl Comp {
    pub fn new(id: &str, name: &str, w: u32, h: u32, fps: f64) -> Comp {
        Comp {
            id: id.to_string(),
            name: name.to_string(),
            w,
            h,
            fps,
            dur: None,
            bg: Color::BLACK,
            tracks: vec![Track::new("V1", TrackKind::Video), Track::new("A1", TrackKind::Audio)],
            markers: vec![],
            master: Master::default(),
            shutter: 180.0,
            work: None,
            buses: vec![],
            layers: false,
            exposed: vec![],
        }
    }

    pub fn content_end(&self) -> f64 {
        self.tracks.iter().map(|t| t.end()).fold(0.0, f64::max)
    }

    pub fn duration(&self) -> f64 {
        match self.dur {
            Some(d) => d,
            None => self.content_end(),
        }
    }

    pub fn frame_dur(&self) -> f64 {
        1.0 / self.fps.max(1.0)
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id.eq_ignore_ascii_case(id))
    }

    pub fn track_mut(&mut self, id: &str) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id.eq_ignore_ascii_case(id))
    }

    pub fn vtracks(&self) -> impl Iterator<Item = &Track> {
        let mut v: Vec<&Track> = self.tracks.iter().filter(|t| t.kind == TrackKind::Video).collect();
        v.sort_by_key(|t| t.index());
        v.into_iter()
    }

    pub fn atracks(&self) -> impl Iterator<Item = &Track> {
        let mut v: Vec<&Track> = self.tracks.iter().filter(|t| t.kind == TrackKind::Audio).collect();
        v.sort_by_key(|t| t.index());
        v.into_iter()
    }

    pub fn track_count(&self, kind: TrackKind) -> usize {
        self.tracks.iter().filter(|t| t.kind == kind).map(|t| t.index()).max().unwrap_or(0)
    }

    /// Ensures tracks V1..Vn (or A1..An) exist up to `idx`. Returns the track id.
    pub fn ensure_track(&mut self, kind: TrackKind, idx: usize) -> String {
        let p = if kind == TrackKind::Video { "V" } else { "A" };
        for i in 1..=idx.max(1) {
            let id = format!("{p}{i}");
            if self.track(&id).is_none() {
                self.tracks.push(Track::new(&id, kind));
            }
        }
        self.sort_tracks();
        format!("{p}{}", idx.max(1))
    }

    pub fn sort_tracks(&mut self) {
        self.tracks.sort_by_key(|t| (if t.kind == TrackKind::Video { 0 } else { 1 }, t.index()));
    }

    pub fn find_item(&self, id: &str) -> Option<(&Track, &Item)> {
        for t in &self.tracks {
            for i in &t.items {
                if i.id == id {
                    return Some((t, i));
                }
            }
        }
        None
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.tracks.iter().flat_map(|t| t.items.iter())
    }
}

impl Project {
    pub fn new(name: &str, w: u32, h: u32, fps: f64) -> Project {
        let mut p = Project {
            v: FORMAT_VERSION,
            name: name.to_string(),
            main: String::new(),
            media: vec![],
            comps: vec![],
            seq: 0,
            mseq: 0,
            cseq: 0,
            analysis: BTreeMap::new(),
            grades: BTreeMap::new(),
            stills: BTreeMap::new(),
            camsolves: BTreeMap::new(),
            brand: Brand::default(),
            stabs: BTreeMap::new(),
            audio: BTreeMap::new(),
        };
        let id = p.next_comp_id();
        p.comps.push(Comp::new(&id, "Main", w, h, fps));
        p.main = id;
        p
    }

    pub fn next_item_id(&mut self, kind: ItemKind) -> String {
        self.seq += 1;
        format!("{}{}", kind.prefix(), self.seq)
    }

    pub fn next_media_id(&mut self) -> String {
        self.mseq += 1;
        format!("m{}", self.mseq)
    }

    pub fn next_comp_id(&mut self) -> String {
        self.cseq += 1;
        format!("s{}", self.cseq)
    }

    pub fn comp(&self, id: &str) -> Option<&Comp> {
        self.comps.iter().find(|c| c.id == id || c.name.eq_ignore_ascii_case(id))
    }

    pub fn comp_mut(&mut self, id: &str) -> Option<&mut Comp> {
        self.comps.iter_mut().find(|c| c.id == id || c.name.eq_ignore_ascii_case(id))
    }

    pub fn main_comp(&self) -> Option<&Comp> {
        self.comp(&self.main)
    }

    pub fn media(&self, id: &str) -> Option<&Media> {
        self.media.iter().find(|m| m.id == id).or_else(|| self.media.iter().find(|m| m.name.eq_ignore_ascii_case(id)))
    }

    /// Finds an item by id or name anywhere in the project. Returns (comp index, track index, item index).
    pub fn locate(&self, key: &str) -> Option<(usize, usize, usize)> {
        let mut by_name = None;
        for (ci, c) in self.comps.iter().enumerate() {
            for (ti, t) in c.tracks.iter().enumerate() {
                for (ii, it) in t.items.iter().enumerate() {
                    if it.id == key {
                        return Some((ci, ti, ii));
                    }
                    if by_name.is_none() && it.name.as_deref().map(|n| n.eq_ignore_ascii_case(key)).unwrap_or(false) {
                        by_name = Some((ci, ti, ii));
                    }
                }
            }
        }
        by_name
    }

    pub fn item(&self, key: &str) -> Option<&Item> {
        self.locate(key).map(|(c, t, i)| &self.comps[c].tracks[t].items[i])
    }

    pub fn item_mut(&mut self, key: &str) -> Option<&mut Item> {
        self.locate(key).map(move |(c, t, i)| &mut self.comps[c].tracks[t].items[i])
    }

    /// Makes a project read from a file consistent (hand edits, older versions, a tool
    /// that was interrupted): a main comp exists, comps have a usable size, frame rate
    /// and work area, items have a length, every item id is unique and the id counters
    /// are past every id in use (so new items never collide with old ones). Returns
    /// what had to change, in words.
    pub fn repair(&mut self) -> Vec<String> {
        let mut notes = vec![];
        if self.comps.is_empty() {
            let id = self.next_comp_id();
            self.comps.push(Comp::new(&id, "Main", 1920, 1080, 30.0));
            notes.push("the project had no sequence: added an empty 1920x1080 one".to_string());
        }
        if self.comp(&self.main).is_none() {
            self.main = self.comps[0].id.clone();
            notes.push(format!("its main sequence was missing: {} is the main one now", self.main));
        }
        let num = |id: &str| id.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse::<u64>().ok();
        let max_item = self.comps.iter().flat_map(|c| c.items()).filter_map(|i| num(&i.id)).max().unwrap_or(0);
        let max_media = self.media.iter().filter_map(|m| m.id.strip_prefix('m').and_then(|n| n.parse().ok())).max().unwrap_or(0);
        let max_comp = self.comps.iter().filter_map(|c| c.id.strip_prefix('s').and_then(|n| n.parse().ok())).max().unwrap_or(0);
        self.seq = self.seq.max(max_item);
        self.mseq = self.mseq.max(max_media);
        self.cseq = self.cseq.max(max_comp);
        // two items with one id can't be told apart by any edit: renumber the later one
        let mut seen = std::collections::HashSet::new();
        let mut renamed = vec![];
        for ci in 0..self.comps.len() {
            for ti in 0..self.comps[ci].tracks.len() {
                for ii in 0..self.comps[ci].tracks[ti].items.len() {
                    let id = self.comps[ci].tracks[ti].items[ii].id.clone();
                    if !seen.insert(id.clone()) {
                        let kind = self.comps[ci].tracks[ti].items[ii].kind;
                        let new = self.next_item_id(kind);
                        seen.insert(new.clone());
                        self.comps[ci].tracks[ti].items[ii].id = new.clone();
                        renamed.push(format!("{id}->{new}"));
                    }
                }
            }
        }
        if !renamed.is_empty() {
            notes.push(format!("renumbered items that shared an id: {}", renamed.join(", ")));
        }
        let mut fixed_items = 0;
        for c in &mut self.comps {
            if !(c.fps.is_finite() && c.fps > 0.0 && c.fps <= 1000.0) {
                notes.push(format!("{} had an unusable frame rate ({}): set to 30 fps", c.id, c.fps));
                c.fps = 30.0;
            }
            if c.w == 0 || c.h == 0 {
                notes.push(format!("{} had no frame size: set to 1920x1080", c.id));
                c.w = 1920;
                c.h = 1080;
            }
            if !c.shutter.is_finite() {
                c.shutter = 180.0;
            }
            if c.dur.is_some_and(|d| !(d.is_finite() && d > 0.0)) {
                c.dur = None;
            }
            if c.work.is_some_and(|(a, b)| !(a.is_finite() && b.is_finite() && b > a)) {
                c.work = None;
            }
            let frame = c.frame_dur();
            for t in &mut c.tracks {
                for it in &mut t.items {
                    if !it.start.is_finite() {
                        it.start = 0.0;
                        fixed_items += 1;
                    }
                    if !(it.dur.is_finite() && it.dur > 0.0) {
                        it.dur = frame;
                        fixed_items += 1;
                    }
                    if !it.src_in.is_finite() {
                        it.src_in = 0.0;
                        fixed_items += 1;
                    }
                }
            }
        }
        if fixed_items > 0 {
            notes.push(format!("fixed {fixed_items} item time{} that couldn't be used (no length or no start)", if fixed_items == 1 { "" } else { "s" }));
        }
        let unknown = self
            .comps
            .iter()
            .flat_map(|c| c.items())
            .filter(|it| match (it.kind, it.src.as_deref()) {
                (ItemKind::Clip, Some(s)) => self.media(s).is_none(),
                (ItemKind::Comp, Some(s)) => self.comp(s).is_none(),
                _ => false,
            })
            .count();
        if unknown > 0 {
            notes.push(format!("{unknown} clip{} refer to media or sequences that aren't in the project (they show nothing)", if unknown == 1 { "" } else { "s" }));
        }
        notes
    }

    /// True if `comp` (directly or transitively) nests `target`.
    pub fn comp_contains(&self, comp: &str, target: &str, depth: usize) -> bool {
        if depth > 32 {
            return true;
        }
        let Some(c) = self.comp(comp) else { return false };
        for it in c.items() {
            if it.kind == ItemKind::Comp {
                if let Some(src) = &it.src {
                    if src == target || self.comp_contains(src, target, depth + 1) {
                        return true;
                    }
                }
            }
        }
        false
    }
}
