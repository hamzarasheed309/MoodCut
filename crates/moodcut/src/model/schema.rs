//! Schema-driven property catalog. Every animatable property in MoodCut is
//! declared here once; validation, defaults, value parsing, the `help` tool and
//! the GUI inspector are all generated from these tables.

use super::project::ItemKind;
use super::value::{fmt_num, Val};
use anyhow::{anyhow, bail, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum T {
    Num,
    Vec2,
    Color,
    Str,
    Bool,
    Enum(&'static [&'static str]),
}

/// Unit hint used for parsing and docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum U {
    None,
    Px,
    Deg,
    /// 0..1 fraction; accepts `50%`.
    Frac,
    /// Multiplier; accepts `120%`.
    Mult,
    Db,
    Sec,
    /// 0..100 percent.
    Pct,
    Hz,
    Ms,
}

#[derive(Clone, Copy, Debug)]
pub enum D {
    N(f64),
    V(f64, f64),
    C(&'static str),
    S(&'static str),
    B(bool),
    /// Comp center (positions).
    Center,
    CompW,
    CompH,
}

#[derive(Debug)]
pub struct P {
    pub name: &'static str,
    pub t: T,
    pub d: D,
    pub min: f64,
    pub max: f64,
    pub u: U,
    pub anim: bool,
    pub desc: &'static str,
    pub alias: &'static [&'static str],
}

const INF: f64 = f64::INFINITY;

macro_rules! p {
    ($n:expr, $t:expr, $d:expr, $min:expr, $max:expr, $u:expr, $desc:expr) => {
        P { name: $n, t: $t, d: $d, min: $min, max: $max, u: $u, anim: true, desc: $desc, alias: &[] }
    };
    ($n:expr, $t:expr, $d:expr, $min:expr, $max:expr, $u:expr, $desc:expr, [$($a:expr),*]) => {
        P { name: $n, t: $t, d: $d, min: $min, max: $max, u: $u, anim: true, desc: $desc, alias: &[$($a),*] }
    };
}
macro_rules! ps {
    ($n:expr, $t:expr, $d:expr, $desc:expr) => {
        P { name: $n, t: $t, d: $d, min: -INF, max: INF, u: U::None, anim: false, desc: $desc, alias: &[] }
    };
    ($n:expr, $t:expr, $d:expr, $desc:expr, [$($a:expr),*]) => {
        P { name: $n, t: $t, d: $d, min: -INF, max: INF, u: U::None, anim: false, desc: $desc, alias: &[$($a),*] }
    };
}

/// Shared controls for color effects: a local spatial mask and Resolve-style
/// node mix. Appended by `effect_params` to keep native effect tables concise.
pub static COLOR_FX_MASK: P = ps!("mask", Str, S(""), "Limit the effect to a mask window: m1, m1+m2 (union), m1*m2 (intersection), -m1 (outside)");
pub static COLOR_FX_MIX: P = p!("mix", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend this effect with its input");
/// Node structure on an effect stack (Resolve-style): a parallel node takes
/// the same input as the effect before it and adds its change.
pub static FX_PARALLEL: P = ps!("parallel", Bool, B(false), "Parallel node: take the same input as the effect before it and add this effect's change to that one's (Resolve parallel mixer)", ["par"]);
pub static FX_NODE: P = ps!("node", Str, S(""), "Grade node: consecutive effects with the same node label are one Resolve node (one window, one key mix); see help grade", ["nodename"]);
/// Layer mixer node (Resolve): same input as the node before it, composited on top by its window.
pub static FX_LAYER: P = ps!("layer", Bool, B(false), "Layer mixer node: take the same input as the node before it and composite the result on top, keyed by its window (composite= sets the mode)", ["layermixer"]);
pub const COMPOSITE_MODES: &[&str] = &["normal", "add", "subtract", "multiply", "screen", "overlay", "softlight", "hardlight", "darken", "lighten", "difference", "color", "luminosity"];
pub static FX_COMPOSITE: P = ps!("composite", Enum(COMPOSITE_MODES), S("normal"), "Layer mixer composite mode of a layer node", ["compositemode"]);
/// Wet/dry for audio effects (the audio twin of the color `mix`).
pub static AFX_MIX: P = P { name: "mix", t: T::Num, d: D::N(1.0), min: 0.0, max: 1.0, u: U::Frac, anim: false, desc: "Wet/dry: 1 = fully processed, 0.5 = half (parallel processing)", alias: &["wet"] };
/// A static (not animatable) number with a range: audio effect settings.
macro_rules! pr {
    ($n:expr, $d:expr, $min:expr, $max:expr, $desc:expr) => {
        P { name: $n, t: Num, d: N($d), min: $min, max: $max, u: U::None, anim: false, desc: $desc, alias: &[] }
    };
}

use D::*;
use T::*;

pub const BLEND_MODES: &[&str] = &[
    "normal", "multiply", "screen", "overlay", "darken", "lighten", "colordodge", "colorburn", "hardlight", "softlight", "difference",
    "exclusion", "hue", "saturation", "color", "luminosity", "add", "subtract", "divide", "linearburn", "lineardodge", "linearlight",
    "vividlight", "pinlight", "hardmix", "darkercolor", "lightercolor", "dissolve", "stencilalpha", "stencilluma", "silhouettealpha",
    "silhouetteluma",
];

/// Timeline label colors (Premiere/AE labels); organizing only.
pub const LABELS: &[&str] = &["none", "red", "orange", "yellow", "green", "aqua", "blue", "violet", "pink", "gray"];

pub static LAYER: &[P] = &[
    p!("pos", Vec2, Center, -INF, INF, U::Px, "Position in comp pixels (accepts center, top, bottom-left, 50%,80% ...)", ["position", "p", "xy"]),
    p!("scale", Vec2, V(1.0, 1.0), -100.0, 100.0, U::Mult, "Scale factor (1 = 100%, accepts 120% or 1.2 or 1.2,0.8)", ["s", "size%"]),
    p!("rot", Num, N(0.0), -INF, INF, U::Deg, "Rotation in degrees (clockwise)", ["rotation", "r", "angle"]),
    p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity 0-1 (accepts 50%)", ["o", "alpha"]),
    p!("anchor", Vec2, V(0.5, 0.5), -INF, INF, U::Frac, "Anchor point as fraction of layer bounds (0.5,0.5 = center)", ["ap"]),
    p!("rx", Num, N(0.0), -INF, INF, U::Deg, "3D rotation around X axis (degrees, perspective)", ["rotx", "tilt"]),
    p!("ry", Num, N(0.0), -INF, INF, U::Deg, "3D rotation around Y axis (degrees, perspective)", ["roty", "swing"]),
    p!("z", Num, N(0.0), -INF, INF, U::Px, "3D depth (positive = farther, perspective)"),
    p!("skew", Num, N(0.0), -85.0, 85.0, U::Deg, "Horizontal skew in degrees"),
    ps!("blend", Enum(BLEND_MODES), S("normal"), "Blend mode", ["mode"]),
    ps!("mblur", Bool, B(false), "Motion blur for animated transforms", ["motionblur"]),
    ps!("3d", Bool, B(false), "3D layer: seen through the comp camera even without rotation or depth", ["threed", "layer3d"]),
    ps!("label", Enum(LABELS), S("none"), "Label color in the timeline (organizing only)"),
    // After Effects layer switches
    ps!("solo", Bool, B(false), "Solo switch: while any layer is soloed only soloed layers show", ["sololayer"]),
    ps!("shy", Bool, B(false), "Shy switch: hidden from the timeline when Hide Shy Layers is on (still renders)"),
    ps!("lock", Bool, B(false), "Lock switch: the layer refuses edits until unlocked", ["locked"]),
    ps!("guide", Bool, B(false), "Guide layer: shows in previews, never in renders", ["guidelayer"]),
    ps!("preserve", Bool, B(false), "Preserve Underlying Transparency (T): the layer shows only where layers below it are", ["preservetransparency", "stencil"]),
    ps!("effects", Bool, B(true), "Effects switch (fx): off turns every effect of the layer off at once", ["fxon"]),
    ps!("autoOrient", Enum(&["off", "path", "camera"]), S("off"), "Auto-orient: off, along its motion path (its rotation follows the direction it moves), or towards the camera (a 3D layer keeps facing it)", ["autoorientation", "orient"]),
    // Material Options: how 3D layers take the comp's lights
    ps!("castShadows", Enum(&["off", "on", "only"]), S("off"), "Material: cast shadows on other 3D layers from lights with shadows=1 (only = the shadow without the layer)", ["castsshadows", "casts"]),
    p!("lightTrans", Num, N(0.0), 0.0, 100.0, U::Pct, "Material: light transmission % (light passes through it, like colored glass)", ["lighttransmission"]),
    ps!("acceptShadows", Bool, B(true), "Material: shows the shadows other layers cast on it", ["acceptsshadows"]),
    ps!("acceptLights", Bool, B(true), "Material: lit by the comp's lights (off: full brightness whatever the lights)", ["acceptslights"]),
    p!("ambient", Num, N(100.0), 0.0, 100.0, U::Pct, "Material: ambient light reflected %"),
    p!("diffuse", Num, N(50.0), 0.0, 100.0, U::Pct, "Material: diffuse light reflected % (the light's main effect)"),
    p!("specular", Num, N(50.0), 0.0, 100.0, U::Pct, "Material: specular highlight %", ["specularintensity"]),
    p!("shininess", Num, N(5.0), 0.0, 100.0, U::Pct, "Material: specular shininess % (higher = a smaller, sharper highlight)", ["specularshininess"]),
    p!("metal", Num, N(100.0), 0.0, 100.0, U::Pct, "Material: highlight color from the layer (100) or the light (0) %"),
    p!("extrude", Num, N(0.0), 0.0, 5000.0, U::Px, "3D extrusion depth px for text, shapes and solids (3D layers): solid letters and logos", ["extrusion", "extrusiondepth"]),
    p!("extrudeColor", Color, C("none"), -INF, INF, U::None, "Extrusion side color (none = a darker shade of the layer)", ["sidecolor"]),
];

pub static CLIP: &[P] = &[
    ps!("speed", Num, N(1.0), "Playback speed (2 = 2x faster, 50% = half). Changes duration via the speed command", ["spd"]),
    ps!("reverse", Bool, B(false), "Play backwards", ["rev"]),
    ps!("fit", Enum(&["fit", "fill", "blur", "stretch", "none"]), S("fit"), "How media is fitted into the comp (blur: fitted over a blurred fill of itself)"),
    ps!("hold", Bool, B(false), "Freeze frame (shows the in-point frame)", ["freeze"]),
    p!("remap", Num, N(-1.0), -1.0, INF, U::Sec, "Time remap: keyframes map item time -> source seconds (-1 = off)"),
    ps!("interp", Enum(&["none", "blend", "flow"]), S("none"), "Slow-motion frame interpolation"),
    ps!("input", Enum(INPUT_PROFILES), S("auto"), "Input color transform to Rec.709, applied while decoding at source precision: auto (HLG/PQ from the file's tags), rec709, slog3, logc3, logc4, vlog, clog3, dlog, hlg, pq", ["colorspace", "log"]),
    p!("vol", Num, N(0.0), -96.0, 24.0, U::Db, "Audio gain in dB (accepts -6dB)", ["volume", "gain"]),
    p!("pan", Num, N(0.0), -1.0, 1.0, U::None, "Stereo pan -1 (left) .. 1 (right); keyframe it to move the sound"),
    ps!("mute", Bool, B(false), "Mute the clip's audio"),
    ps!("fadeIn", Num, N(0.0), "Audio fade-in seconds", ["afadein"]),
    ps!("fadeOut", Num, N(0.0), "Audio fade-out seconds", ["afadeout"]),
    ps!("fadeCurve", Enum(&["linear", "log", "exp", "scurve", "power"]), S("linear"), "Audio fade shape: log starts fast, exp starts slow, scurve eases both ends, power is equal-power", ["curve"]),
];

/// Camera log and HDR transfer functions `input=` converts from.
/// Encodings the `cst` effect converts between.
pub const CST_SPACES: &[&str] = &["rec709", "srgb", "linear", "acescct", "slog3", "logc3", "logc4", "vlog", "clog3", "dlog", "hlg", "pq"];

pub const INPUT_PROFILES: &[&str] = &["auto", "rec709", "slog3", "logc3", "logc4", "vlog", "clog3", "dlog", "hlg", "pq"];

pub static NESTED: &[P] = &[
    ps!("speed", Num, N(1.0), "Playback speed of the nested comp"),
    ps!("fit", Enum(&["none", "fit", "fill", "stretch"]), S("none"), "How the nested comp is fitted"),
    p!("remap", Num, N(-1.0), -1.0, INF, U::Sec, "Time remap keyframes -> nested comp seconds (-1 = off)"),
    p!("vol", Num, N(0.0), -96.0, 24.0, U::Db, "Audio gain of the nested comp in dB", ["volume"]),
    ps!("mute", Bool, B(false), "Mute nested audio"),
    ps!("collapse", Bool, B(false), "Collapse Transformations / Continuously Rasterize: the precomp's layers draw straight into this comp through the layer's transform (not cropped to the precomp's frame, type and shapes sharp at any scale, and with no effects, masks or matte on this layer their blend modes reach the layers below)", ["collapsetransformations", "continuouslyrasterize", "rasterize"]),
    ps!("reverse", Bool, B(false), "Time-Reverse Layer: the nested comp plays backwards (picture)", ["rev", "timereverse"]),
    ps!("hold", Bool, B(false), "Freeze Frame: holds the nested comp on its in-point frame", ["freeze"]),
    p!("fps", Num, N(0.0), 0.0, 240.0, U::None, "Preserve frame rate when nested: the precomp steps at this rate (0 = the comp's own rate, smooth)", ["framerate", "preservefps"]),
];

/// The words of a text layer, as an Essential Property (`comp expose s2 t1.text`).
pub static ESS_TEXT: P = p!("text", Str, S(""), -INF, INF, U::None, "Text content", ["content", "source", "sourcetext"]);

pub const WEIGHTS: &[(&str, f64)] = &[
    ("thin", 100.0),
    ("extralight", 200.0),
    ("light", 300.0),
    ("regular", 400.0),
    ("normal", 400.0),
    ("medium", 500.0),
    ("semibold", 600.0),
    ("bold", 700.0),
    ("extrabold", 800.0),
    ("black", 900.0),
    ("heavy", 900.0),
];

pub static TEXT: &[P] = &[
    ps!("font", Str, S("Inter"), "Font family (system fonts; Inter is bundled)", ["family"]),
    ps!("weight", Num, N(700.0), "Font weight 100-900 or thin/light/regular/medium/semibold/bold/black", ["w8", "fw"]),
    ps!("italic", Bool, B(false), "Italic style"),
    p!("size", Num, N(96.0), 1.0, 2000.0, U::Px, "Font size in px", ["fontsize", "fs"]),
    p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Text fill color", ["fill", "c"]),
    p!("color2", Color, C("none"), -INF, INF, U::None, "Second fill color for a vertical gradient (none = solid)", ["gradient"]),
    p!("stroke", Color, C("none"), -INF, INF, U::None, "Outline color"),
    p!("strokeW", Num, N(0.0), 0.0, 200.0, U::Px, "Outline width", ["strokewidth", "sw"]),
    ps!("align", Enum(&["center", "left", "right"]), S("center"), "Horizontal alignment"),
    p!("lineH", Num, N(1.15), 0.5, 4.0, U::Mult, "Line height multiplier", ["lineheight", "leading"]),
    p!("tracking", Num, N(0.0), -200.0, 2000.0, U::Px, "Letter spacing in px", ["letterspacing", "spacing"]),
    ps!("boxW", Num, N(0.0), "Wrap width in px (0 = no wrapping)", ["wrap", "maxwidth"]),
    ps!("caps", Bool, B(false), "Render in UPPERCASE", ["upper", "uppercase"]),
    p!("bg", Color, C("none"), -INF, INF, U::None, "Background box color (caption style)", ["box", "background"]),
    p!("bgPad", Num, N(18.0), 0.0, 500.0, U::Px, "Background box padding"),
    p!("bgRadius", Num, N(14.0), 0.0, 500.0, U::Px, "Background box corner radius"),
    ps!("bgMode", Enum(&["block", "line"]), S("line"), "One box for the block or one per line"),
    p!("shadow", Color, C("none"), -INF, INF, U::None, "Drop shadow color (e.g. #000000aa)"),
    p!("shadowX", Num, N(0.0), -500.0, 500.0, U::Px, "Shadow X offset"),
    p!("shadowY", Num, N(6.0), -500.0, 500.0, U::Px, "Shadow Y offset"),
    p!("shadowBlur", Num, N(14.0), 0.0, 200.0, U::Px, "Shadow blur radius"),
    p!("reveal", Num, N(1.0), 0.0, 1.0, U::Frac, "Fraction of characters visible (typewriter style; animate 0->1)"),
    ps!("onPath", Str, S(""), "Text on a path: an SVG path in layer px ('M-400,0 C-200,-260 200,-260 400,0'); the letters follow it and align= picks start, center or end", ["textpath"]),
    p!("pathOffset", Num, N(0.0), -INF, INF, U::Pct, "Text on a path: slide along it, % of its length (animate it to run the text along)", ["firstmargin"]),
    ps!("pathPerp", Bool, B(true), "Text on a path: letters turn with the path", ["perpendicular"]),
];

pub static SOLID: &[P] = &[
    p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Fill color", ["fill", "c"]),
    p!("color2", Color, C("none"), -INF, INF, U::None, "Gradient end color (none = solid)"),
    ps!("gradType", Enum(&["linear", "radial"]), S("linear"), "Gradient type"),
    p!("gradAngle", Num, N(90.0), -INF, INF, U::Deg, "Linear gradient angle (90 = top to bottom)"),
    p!("w", Num, CompW, 0.0, 100000.0, U::Px, "Width (default comp width)", ["width"]),
    p!("h", Num, CompH, 0.0, 100000.0, U::Px, "Height (default comp height)", ["height"]),
    p!("radius", Num, N(0.0), 0.0, 100000.0, U::Px, "Corner radius", ["round", "corner"]),
];

/// Camera layer (uses the layer's pos, z, rx, ry, rot as its position and orientation).
pub static CAMERA: &[P] = &[
    p!("zoom", Num, N(0.0), 0.0, 100000.0, U::Px, "Focal length in px (0 = default: 0.926 x comp width, like a 50mm lens)", ["focal"]),
    p!("poi", Vec2, Center, -INF, INF, U::Px, "Point of interest the camera aims at (two-node camera)", ["target", "lookat"]),
    p!("poiZ", Num, N(0.0), -INF, INF, U::Px, "Depth of the point of interest"),
    ps!("aim", Bool, B(true), "Aim at the point of interest (off: one-node camera aimed with rx/ry/rot)"),
    ps!("dof", Bool, B(false), "Depth of field: 3D layers nearer or farther than the focus distance blur", ["depthoffield"]),
    p!("focus", Num, N(0.0), 0.0, 1e7, U::Px, "Focus distance from the camera px (0 = the zoom, where z=0 layers sit for the default camera)", ["focusdistance", "focusdist"]),
    p!("aperture", Num, N(25.0), 0.0, 10000.0, U::Px, "Aperture px: bigger = shallower focus and stronger blur"),
    p!("blurLevel", Num, N(100.0), 0.0, 1000.0, U::Pct, "Depth of field blur %", ["bluramount"]),
];

/// Inputs Set Channels can take an output channel from.
pub const CHANNEL_SRC: &[&str] = &["red", "green", "blue", "alpha", "luma", "hue", "lightness", "saturation", "full", "off"];
pub const WARP_STYLES: &[&str] = &["arc", "arclower", "arcupper", "arch", "bulge", "shelllower", "shellupper", "flag", "wave", "fish", "rise", "fisheye", "inflate", "squeeze", "twist"];
pub const PARTICLE_TYPES: &[&str] = &["faded", "disc", "spark", "star", "square", "line", "ring", "bubble"];

pub const LIGHT_TYPES: &[&str] = &["spot", "point", "parallel", "ambient"];

/// Light layer (uses the layer's pos and z as its position).
pub static LIGHT: &[P] = &[
    ps!("type", Enum(LIGHT_TYPES), S("spot"), "Light type: spot (a cone aimed at poi), point (every direction, like a bulb), parallel (sunlight from pos toward poi), ambient (everywhere, no direction or shadows)", ["lighttype", "kind"]),
    p!("intensity", Num, N(100.0), 0.0, 1000.0, U::Pct, "Intensity %"),
    p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Light color", ["c"]),
    p!("cone", Num, N(90.0), 1.0, 180.0, U::Deg, "Spot cone angle (degrees)", ["coneangle"]),
    p!("feather", Num, N(50.0), 0.0, 100.0, U::Pct, "Spot cone feather % (soft edge of the pool of light)", ["conefeather"]),
    ps!("falloff", Enum(&["none", "smooth", "inverse"]), S("none"), "Falloff: none, smooth (fades from radius over falloffDist), inverse (inverse square, clamped)"),
    p!("radius", Num, N(500.0), 0.0, 1e7, U::Px, "Falloff starts this far from the light (px)"),
    p!("falloffDist", Num, N(500.0), 0.0, 1e7, U::Px, "Smooth falloff distance (px)", ["falloffdistance"]),
    ps!("shadows", Bool, B(false), "Casts shadows (from 3D layers with castShadows=on)", ["castsshadows"]),
    p!("darkness", Num, N(100.0), 0.0, 100.0, U::Pct, "Shadow darkness %", ["shadowdarkness"]),
    p!("diffusion", Num, N(0.0), 0.0, 1000.0, U::Px, "Shadow diffusion px (soft shadows)", ["shadowdiffusion"]),
    p!("poi", Vec2, Center, -INF, INF, U::Px, "Point of interest the spot or parallel light aims at", ["target", "lookat"]),
    p!("poiZ", Num, N(0.0), -INF, INF, U::Px, "Depth of the point of interest"),
];

pub static NONE: &[P] = &[];

pub fn item_props(kind: ItemKind) -> &'static [P] {
    match kind {
        ItemKind::Clip => CLIP,
        ItemKind::Text => TEXT,
        ItemKind::Solid => SOLID,
        ItemKind::Comp => NESTED,
        ItemKind::Camera => CAMERA,
        ItemKind::Light => LIGHT,
        ItemKind::Shape | ItemKind::Adjust | ItemKind::Null => NONE,
    }
}

// ---------------------------------------------------------------- shapes

pub static SHAPE_COMMON: &[P] = &[
    p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Offset of the shape inside its layer (px)", ["at", "xy0"]),
    p!("fill", Color, C("#ffffff"), -INF, INF, U::None, "Fill color (none = no fill)", ["color", "c"]),
    p!("fill2", Color, C("none"), -INF, INF, U::None, "Gradient end color (none = solid fill)", ["gradient"]),
    ps!("gradType", Enum(&["linear", "radial"]), S("linear"), "Gradient type"),
    p!("gradAngle", Num, N(90.0), -INF, INF, U::Deg, "Linear gradient angle"),
    p!("stroke", Color, C("none"), -INF, INF, U::None, "Stroke color"),
    p!("strokeW", Num, N(0.0), 0.0, 1000.0, U::Px, "Stroke width", ["sw", "strokewidth"]),
    ps!("dash", Str, S(""), "Dash pattern e.g. '20,10'"),
    ps!("cap", Enum(&["round", "butt", "square"]), S("round"), "Stroke line cap"),
    ps!("join", Enum(&["round", "miter", "bevel"]), S("round"), "Stroke line join"),
    p!("trimStart", Num, N(0.0), 0.0, 100.0, U::Pct, "Trim paths start % (stroke draw-on)", ["ts"]),
    p!("trimEnd", Num, N(100.0), 0.0, 100.0, U::Pct, "Trim paths end % (animate 0->100 to draw on)", ["te"]),
    p!("trimOffset", Num, N(0.0), -INF, INF, U::Pct, "Trim paths offset %"),
    p!("rot", Num, N(0.0), -INF, INF, U::Deg, "Shape rotation"),
    p!("scale", Vec2, V(1.0, 1.0), -100.0, 100.0, U::Mult, "Shape scale"),
    p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Shape opacity"),
    p!("repeat", Num, N(0.0), 0.0, 500.0, U::None, "Repeater: number of extra copies", ["copies"]),
    p!("repOffset", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Repeater offset per copy"),
    p!("repRot", Num, N(0.0), -INF, INF, U::Deg, "Repeater rotation per copy"),
    p!("repScale", Vec2, V(1.0, 1.0), -100.0, 100.0, U::Mult, "Repeater scale per copy"),
    p!("repOpacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity of the last copy (fades across copies)"),
    // path operators (After Effects shape layer operators)
    p!("roundCorners", Num, N(0.0), 0.0, 1e5, U::Px, "Round Corners radius px", ["roundness"]),
    p!("pucker", Num, N(0.0), -100.0, 100.0, U::Pct, "Pucker & Bloat %: negative puckers (spiky), positive bloats (puffy)", ["bloat", "puckerbloat"]),
    p!("twist", Num, N(0.0), -INF, INF, U::Deg, "Twist: turns the path more toward its outside (degrees)"),
    p!("zigzag", Num, N(0.0), 0.0, 1e4, U::Px, "Zig Zag size px"),
    p!("ridges", Num, N(10.0), 1.0, 1000.0, U::None, "Zig Zag ridges along each path"),
    ps!("zigzagSmooth", Bool, B(false), "Zig Zag as smooth waves instead of corners"),
    p!("wiggle", Num, N(0.0), 0.0, 1e4, U::Px, "Wiggle Paths size px (animated)", ["wigglesize"]),
    p!("wiggleDetail", Num, N(8.0), 0.1, 100.0, U::None, "Wiggle Paths detail (bumps per 100 px)"),
    p!("wiggleSpeed", Num, N(2.0), 0.0, 100.0, U::Hz, "Wiggle Paths speed (wiggles per second)"),
    p!("offsetPath", Num, N(0.0), 0.0, 1e4, U::Px, "Offset Paths: grow the filled shape outward px", ["offsetpaths"]),
];

pub static SHAPE_RECT: &[P] = &[
    p!("w", Num, N(400.0), 0.0, 100000.0, U::Px, "Width", ["width"]),
    p!("h", Num, N(200.0), 0.0, 100000.0, U::Px, "Height", ["height"]),
    p!("radius", Num, N(0.0), 0.0, 100000.0, U::Px, "Corner radius", ["round", "r"]),
];
pub static SHAPE_ELLIPSE: &[P] = &[
    p!("w", Num, N(200.0), 0.0, 100000.0, U::Px, "Width", ["width", "d"]),
    p!("h", Num, N(200.0), 0.0, 100000.0, U::Px, "Height", ["height"]),
];
pub static SHAPE_POLYGON: &[P] = &[
    p!("points", Num, N(6.0), 3.0, 100.0, U::None, "Number of sides", ["sides", "n"]),
    p!("radius", Num, N(120.0), 0.0, 100000.0, U::Px, "Outer radius", ["r"]),
];
pub static SHAPE_STAR: &[P] = &[
    p!("points", Num, N(5.0), 2.0, 100.0, U::None, "Number of points", ["n"]),
    p!("r1", Num, N(120.0), 0.0, 100000.0, U::Px, "Outer radius", ["radius", "outer"]),
    p!("r2", Num, N(55.0), 0.0, 100000.0, U::Px, "Inner radius", ["inner"]),
];
pub static SHAPE_PATH: &[P] = &[ps!("d", Str, S("M-100,0 L100,0"), "SVG path data, e.g. 'M0,0 C50,-80 150,-80 200,0'", ["path"])];
pub static SHAPE_LINE: &[P] = &[
    p!("from", Vec2, V(-200.0, 0.0), -INF, INF, U::Px, "Start point (layer px)"),
    p!("to", Vec2, V(200.0, 0.0), -INF, INF, U::Px, "End point (layer px)"),
];
pub static SHAPE_ARROW: &[P] = &[
    p!("from", Vec2, V(-200.0, 0.0), -INF, INF, U::Px, "Tail point"),
    p!("to", Vec2, V(200.0, 0.0), -INF, INF, U::Px, "Head point"),
    p!("head", Num, N(40.0), 0.0, 1000.0, U::Px, "Arrow head size"),
];

pub const SHAPE_KINDS: &[&str] = &["rect", "ellipse", "circle", "polygon", "star", "path", "line", "arrow"];

pub fn shape_props(kind: &str) -> Option<&'static [P]> {
    Some(match kind {
        "rect" | "square" | "box" => SHAPE_RECT,
        "ellipse" | "circle" | "oval" => SHAPE_ELLIPSE,
        "polygon" | "poly" | "triangle" | "hexagon" => SHAPE_POLYGON,
        "star" => SHAPE_STAR,
        "path" => SHAPE_PATH,
        "line" => SHAPE_LINE,
        "arrow" => SHAPE_ARROW,
        _ => return None,
    })
}

pub fn normalize_shape_kind(kind: &str) -> Option<&'static str> {
    Some(match kind.to_ascii_lowercase().as_str() {
        "rect" | "square" | "box" | "rectangle" => "rect",
        "ellipse" | "circle" | "oval" => "ellipse",
        "polygon" | "poly" | "triangle" | "hexagon" => "polygon",
        "star" => "star",
        "path" => "path",
        "line" => "line",
        "arrow" => "arrow",
        _ => return None,
    })
}

// ---------------------------------------------------------------- masks

pub static MASK: &[P] = &[
    p!("x", Num, N(0.5), -INF, INF, U::Frac, "Mask center X as fraction of layer width"),
    p!("y", Num, N(0.5), -INF, INF, U::Frac, "Mask center Y as fraction of layer height"),
    p!("w", Num, N(0.8), 0.0, INF, U::Frac, "Mask width as fraction of layer width", ["width"]),
    p!("h", Num, N(0.8), 0.0, INF, U::Frac, "Mask height as fraction of layer height", ["height"]),
    p!("radius", Num, N(0.0), 0.0, INF, U::Px, "Corner radius (rect masks)", ["round"]),
    P { name: "d", t: Str, d: S(""), min: -INF, max: INF, u: U::None, anim: true, desc: "SVG path in normalized 0..1 layer coordinates; matching paths can morph", alias: &[] },
    p!("points", Num, N(5.0), 2.0, 100.0, U::None, "Polygon/star points"),
    p!("feather", Num, N(0.0), 0.0, 1000.0, U::Px, "Edge feather (px)", ["soft", "blur"]),
    p!("expand", Num, N(0.0), -1000.0, 1000.0, U::Px, "Grow/shrink the mask (px)", ["expansion"]),
    p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Mask opacity"),
    p!("rot", Num, N(0.0), -INF, INF, U::Deg, "Mask rotation"),
    ps!("invert", Bool, B(false), "Invert the mask", ["inv"]),
    ps!("mode", Enum(&["add", "subtract", "intersect", "lighten", "darken", "difference", "none"]), S("add"), "How masks combine (After Effects modes): add sums, subtract cuts, intersect multiplies, lighten/darken keep the larger/smaller, none only defines a window"),
    ps!("cut", Bool, B(true), "Cut the layer to this mask; off (the `window` word) makes it only an effect window", ["cutout"]),
    p!("featherBias", Num, N(0.0), -1.0, 1.0, U::None, "Feather placement: -1 inside the edge, 0 centered, 1 outside", ["fbias"]),
    p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::Frac, "Placement offset (fraction of layer size), applied after the shape; written by `track`"),
    p!("scale", Num, N(1.0), 0.0, 100.0, U::Mult, "Placement scale about the mask center; written by `track mode=similarity`"),
    p!("trot", Num, N(0.0), -INF, INF, U::Deg, "Placement rotation about the mask center; written by `track mode=similarity`"),
    p!("hue", Num, N(0.0), -INF, INF, U::Deg, "hsl masks: hue center in degrees (0 red, 120 green, 240 blue)"),
    p!("hueRange", Num, N(40.0), 0.0, 360.0, U::Deg, "hsl masks: hue width in degrees (360 = any hue)", ["hrange"]),
    p!("satLo", Num, N(0.1), 0.0, 1.0, U::Frac, "hsl masks: lowest saturation selected"),
    p!("satHi", Num, N(1.0), 0.0, 1.0, U::Frac, "hsl masks: highest saturation selected"),
    p!("lumLo", Num, N(0.0), 0.0, 1.0, U::Frac, "hsl/luma masks: lowest luma selected", ["lo"]),
    p!("lumHi", Num, N(1.0), 0.0, 1.0, U::Frac, "hsl/luma masks: highest luma selected", ["hi"]),
    p!("qsoft", Num, N(0.1), 0.0, 1.0, U::Frac, "hsl/luma masks: softness of the selection edges", ["softness"]),
    p!("clean", Num, N(0.0), 0.0, 100.0, U::Px, "Qualifier masks: shrink and blur the key to remove speckle (px)"),
    p!("featherY", Num, N(-1.0), -1.0, 1000.0, U::Px, "Vertical feather (px); -1 = same as feather (AE's two-value feather)", ["fy"]),
    ps!("falloff", Enum(&["smooth", "linear"]), S("smooth"), "Feather falloff: smooth (gaussian) or linear"),
    ps!("vfeather", Str, S(""), "Per-vertex feather on path masks, 'n:px ...' (vertices from 1): positive fades outward, negative inward; others use feather", ["featherpts", "featherpoints"]),
    ps!("smooth", Bool, B(false), "Path masks: RotoBezier, a smooth curve through the vertices with automatic tangents", ["rotobezier"]),
    p!("tension", Num, N(0.0), -1.0, 1.0, U::None, "RotoBezier tension: 0 Catmull-Rom, 1 corners, negative rounder"),
    ps!("mblur", Bool, B(false), "Motion blur on an animated mask (eight samples over the shutter)", ["motionblur"]),
    p!("shutter", Num, N(180.0), 0.0, 720.0, U::Deg, "Mask motion blur shutter angle"),
    p!("refine", Num, N(0.0), 0.0, 200.0, U::Px, "Refine edge: snap the soft edge to the picture's edges within this many px (hair, fur, motion blur)"),
    p!("refineSoft", Num, N(0.2), 0.0, 1.0, U::Frac, "Refine edge smoothness: low keeps fine detail, high smooths"),
    p!("cleanBlack", Num, N(0.0), 0.0, 1.0, U::Frac, "Matte finesse: alpha below this becomes 0 (removes gray in the clear area)"),
    p!("cleanWhite", Num, N(1.0), 0.0, 1.0, U::Frac, "Matte finesse: alpha above this becomes 1 (fills holes in the solid area)"),
    ps!("morph", Enum(&["none", "shrink", "grow", "open", "close"]), S("none"), "Matte finesse morph (Resolve): shrink or grow the matte, open removes specks, close fills small holes"),
    p!("morphR", Num, N(2.0), 0.0, 100.0, U::Px, "Morph radius (px)", ["morphradius"]),
    p!("matteBlur", Num, N(0.0), 0.0, 200.0, U::Px, "Matte finesse: blur the finished matte (px)", ["blurradius", "keyblur"]),
    p!("rLo", Num, N(0.0), 0.0, 1.0, U::Frac, "rgb masks: lowest red selected"),
    p!("rHi", Num, N(1.0), 0.0, 1.0, U::Frac, "rgb masks: highest red selected"),
    p!("gLo", Num, N(0.0), 0.0, 1.0, U::Frac, "rgb masks: lowest green selected"),
    p!("gHi", Num, N(1.0), 0.0, 1.0, U::Frac, "rgb masks: highest green selected"),
    p!("bLo", Num, N(0.0), 0.0, 1.0, U::Frac, "rgb masks: lowest blue selected"),
    p!("bHi", Num, N(1.0), 0.0, 1.0, U::Frac, "rgb masks: highest blue selected"),
    p!("color", Color, C("#d8a080"), -INF, INF, U::None, "3d masks: the key color (pick it with preview pick=x,y)", ["key"]),
    p!("tolerance", Num, N(0.12), 0.0, 1.0, U::Frac, "3d masks: distance from the key color still selected", ["tol"]),
    ps!("trackLost", Str, S(""), "Written by track: ranges (item seconds) where the tracker lost confidence; check reports them"),
];
pub const MASK_KINDS: &[&str] = &["rect", "ellipse", "path", "polygon", "star", "gradient", "hsl", "rgb", "luma", "3d"];

/// Masks whose alpha comes from the layer's own pixels (qualifiers).
pub fn is_pixel_mask(kind: &str) -> bool {
    matches!(kind, "hsl" | "luma" | "rgb" | "3d")
}

/// Effects that accept `mask=` and `mix=`: in-place native effects. Geometry
/// and time effects (and the crop that masks use themselves) are excluded.
pub fn windowable(def: &EffectDef) -> bool {
    def.engine == Engine::Native && !matches!(def.cat, "transition" | "time" | "control") && !matches!(def.name, "transform" | "cornerpin" | "tile" | "crop" | "warpstab")
}

// ---------------------------------------------------------------- text animators

pub static ANIMATOR: &[P] = &[
    ps!("unit", Enum(&["char", "word", "line"]), S("char"), "Animate per character, word or line", ["by"]),
    ps!("order", Enum(&["forward", "reverse", "center", "edges", "random"]), S("forward"), "Stagger order"),
    ps!("stagger", Num, N(0.04), "Delay between units (s)"),
    ps!("dur", Num, N(0.5), "Per-unit animation duration (s)"),
    ps!("delay", Num, N(0.0), "Start delay relative to item start (in) or end (out)"),
    ps!("ease", Str, S("outCubic"), "Easing (see help anim)"),
    ps!("times", Str, S(""), "Explicit unit start times 't0,t1,..' (karaoke); overrides stagger"),
    ps!("opacity", Num, N(1.0), "Opacity of units at the animated extreme", ["o"]),
    ps!("x", Num, N(0.0), "X offset (px)"),
    ps!("y", Num, N(0.0), "Y offset (px)"),
    ps!("scale", Num, N(1.0), "Scale"),
    ps!("rot", Num, N(0.0), "Rotation (deg)"),
    ps!("blur", Num, N(0.0), "Blur (px)"),
    ps!("tracking", Num, N(0.0), "Extra spacing (px)"),
    ps!("color", Color, C("none"), "Color override (none = unchanged)"),
    ps!("freq", Num, N(1.0), "Loop frequency (Hz) for kind=loop"),
    ps!("phase", Num, N(30.0), "Loop phase offset per unit (deg) for kind=loop"),
    // range and wiggly selectors (After Effects text animators)
    p!("start", Num, N(0.0), -INF, INF, U::Pct, "Range selector start % (kind=range)"),
    p!("end", Num, N(100.0), -INF, INF, U::Pct, "Range selector end % (kind=range)"),
    p!("offset", Num, N(0.0), -INF, INF, U::Pct, "Range selector offset % (animate it to sweep the selection across)"),
    p!("amount", Num, N(100.0), -200.0, 200.0, U::Pct, "Selector amount % (range and wiggle)"),
    ps!("shape", Enum(&["square", "rampup", "rampdown", "triangle", "round", "smooth"]), S("square"), "Range selector shape"),
    p!("wiggles", Num, N(2.0), 0.0, 100.0, U::Hz, "Wiggly selector: wiggles per second (kind=wiggle)"),
    p!("correlation", Num, N(50.0), 0.0, 100.0, U::Pct, "Wiggly selector: how alike neighboring units move %"),
    ps!("chars", Str, S("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789#$%&*+=?"), "Decode animator (kind=decode): the characters it scrambles through"),
];
/// Text animator kinds: in/out (time-staggered), loop, hl (karaoke highlight), range and
/// wiggle (After Effects range and wiggly selectors), decode (characters scramble, then resolve).
pub const ANIMATOR_KINDS: &[&str] = &["in", "out", "loop", "hl", "range", "wiggle", "decode"];

// ---------------------------------------------------------------- effects

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    /// Rendered by MoodCut's compositor (animatable, works on any layer).
    Native,
    /// FFmpeg filter applied while decoding media clips (static params).
    Ff,
    /// FFmpeg audio filter.
    Audio,
}

pub struct EffectDef {
    pub name: &'static str,
    pub alias: &'static [&'static str],
    pub engine: Engine,
    pub cat: &'static str,
    pub desc: &'static str,
    pub params: &'static [P],
}

macro_rules! fx {
    ($n:expr, [$($a:expr),*], $e:expr, $cat:expr, $desc:expr, [$($p:expr),* $(,)?]) => {
        EffectDef { name: $n, alias: &[$($a),*], engine: $e, cat: $cat, desc: $desc, params: &[$($p),*] }
    };
}

use Engine::*;

pub static EFFECTS: &[EffectDef] = &[
    // ---- color
    fx!("lumetri", ["grade", "color", "colorgrade"], Native, "color", "Primary color correction with Resolve-style contrast pivot, split toning and creative controls", [
        p!("exposure", Num, N(0.0), -5.0, 5.0, U::None, "Exposure (stops)"),
        p!("contrast", Num, N(0.0), -100.0, 100.0, U::None, "Contrast"),
        p!("pivot", Num, N(0.45), 0.05, 0.95, U::Frac, "Contrast pivot / tonal midpoint"),
        p!("highlights", Num, N(0.0), -100.0, 100.0, U::None, "Highlights"),
        p!("shadows", Num, N(0.0), -100.0, 100.0, U::None, "Shadows"),
        p!("whites", Num, N(0.0), -100.0, 100.0, U::None, "Whites"),
        p!("blacks", Num, N(0.0), -100.0, 100.0, U::None, "Blacks"),
        p!("temp", Num, N(0.0), -100.0, 100.0, U::None, "Temperature (- cool, + warm)", ["temperature"]),
        p!("tint", Num, N(0.0), -100.0, 100.0, U::None, "Tint (- green, + magenta)"),
        p!("sat", Num, N(100.0), 0.0, 300.0, U::None, "Saturation %", ["saturation"]),
        p!("vibrance", Num, N(0.0), -100.0, 100.0, U::None, "Vibrance"),
        p!("fade", Num, N(0.0), 0.0, 100.0, U::None, "Faded film (lifted blacks)"),
        p!("stint", Color, C("none"), -INF, INF, U::None, "Shadow tint for split toning (alpha = strength), e.g. #1b6e8a66", ["shadowtint"]),
        p!("htint", Color, C("none"), -INF, INF, U::None, "Highlight tint for split toning (alpha = strength), e.g. #ff9a4466", ["highlighttint"]),
        ps!("look", Str, S(""), "Creative look last applied with `color <id> <preset>` (a new look replaces it; your own changes are kept)"),
    ]),
    fx!("bc", ["brightness", "contrast", "brightnesscontrast"], Native, "color", "Brightness & contrast", [
        p!("brightness", Num, N(0.0), -100.0, 100.0, U::None, "Brightness", ["b"]),
        p!("contrast", Num, N(0.0), -100.0, 100.0, U::None, "Contrast", ["c"]),
    ]),
    fx!("exposure", [], Native, "color", "Exposure, offset and gamma", [
        p!("stops", Num, N(0.0), -5.0, 5.0, U::None, "Exposure in stops", ["exposure"]),
        p!("offset", Num, N(0.0), -1.0, 1.0, U::None, "Offset"),
        p!("gamma", Num, N(1.0), 0.1, 10.0, U::None, "Gamma correction"),
    ]),
    fx!("levels", [], Native, "color", "Input/output levels", [
        p!("inBlack", Num, N(0.0), 0.0, 1.0, U::Frac, "Input black"),
        p!("inWhite", Num, N(1.0), 0.0, 1.0, U::Frac, "Input white"),
        p!("gamma", Num, N(1.0), 0.1, 10.0, U::None, "Gamma"),
        p!("outBlack", Num, N(0.0), 0.0, 1.0, U::Frac, "Output black"),
        p!("outWhite", Num, N(1.0), 0.0, 1.0, U::Frac, "Output white"),
    ]),
    fx!("curves", ["psarbitrarymap", "arbitrarymap"], Native, "color", "Tone curves from control points 'x,y x,y ...' (0..1)", [
        ps!("master", Str, S(""), "RGB curve points e.g. '0,0 .25,.2 .75,.85 1,1'", ["rgb"]),
        ps!("r", Str, S(""), "Red curve points"),
        ps!("g", Str, S(""), "Green curve points"),
        ps!("b", Str, S(""), "Blue curve points"),
        ps!("luma", Str, S(""), "Luma (Y) curve points: changes brightness without changing saturation (Resolve YRGB)", ["y"]),
    ]),
    fx!("hue", ["huesat", "hsl"], Native, "color", "Hue / saturation / lightness", [
        p!("shift", Num, N(0.0), -360.0, 360.0, U::Deg, "Hue rotation", ["hue"]),
        p!("sat", Num, N(1.0), 0.0, 4.0, U::Mult, "Saturation multiplier", ["saturation"]),
        p!("light", Num, N(0.0), -1.0, 1.0, U::None, "Lightness"),
    ]),
    fx!("saturation", ["sat"], Native, "color", "Saturation", [p!("amount", Num, N(1.0), 0.0, 4.0, U::Mult, "Saturation multiplier (0 = gray)")]),
    fx!("vibrance", [], Native, "color", "Vibrance (protects saturated colors)", [p!("amount", Num, N(0.5), -1.0, 1.0, U::None, "Vibrance")]),
    fx!("temperature", ["wb", "whitebalance"], Native, "color", "White balance shift", [
        p!("temp", Num, N(0.0), -100.0, 100.0, U::None, "Temperature (- cool, + warm)"),
        p!("tint", Num, N(0.0), -100.0, 100.0, U::None, "Tint (- green, + magenta)"),
    ]),
    fx!("tint", [], Native, "color", "Map blacks/whites to colors", [
        p!("black", Color, C("#000000"), -INF, INF, U::None, "Map black to"),
        p!("white", Color, C("#ffffff"), -INF, INF, U::None, "Map white to"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("duotone", [], Native, "color", "Two-color gradient map", [
        p!("dark", Color, C("#1b1464"), -INF, INF, U::None, "Shadow color"),
        p!("light", Color, C("#ff5f6d"), -INF, INF, U::None, "Highlight color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("fill", ["colorize", "colorfill"], Native, "color", "Fill the layer with a color (keeps alpha)", [
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Fill color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("grayscale", ["bw", "blackwhite", "mono", "desaturate"], Native, "color", "Black & white", [p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount")]),
    fx!("sepia", [], Native, "color", "Sepia tone", [p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount")]),
    fx!("invert", ["negative"], Native, "color", "Invert colors", [p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount")]),
    fx!("lut", ["lut3d", "cube"], Native, "color", "Apply a .cube 1D or 3D LUT", [
        ps!("file", Str, S(""), "Path to .cube file", ["path"]),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Intensity"),
    ]),
    fx!("posterize", [], Native, "color", "Reduce color levels", [p!("levels", Num, N(6.0), 2.0, 64.0, U::None, "Levels per channel")]),
    fx!("threshold", [], Native, "color", "Black/white threshold", [p!("level", Num, N(0.5), 0.0, 1.0, U::Frac, "Threshold")]),
    fx!("colorwheels", ["wheels", "liftgammagain", "threeway"], Native, "color", "Primary color wheels: tint lift / gamma / gain / offset and shift their brightness", [
        p!("shadows", Color, C("none"), -INF, INF, U::None, "Shadow (lift) tint, e.g. #2a6cff40", ["lift"]),
        p!("midtones", Color, C("none"), -INF, INF, U::None, "Midtone (gamma) tint", ["mids", "gamma"]),
        p!("highlights", Color, C("none"), -INF, INF, U::None, "Highlight (gain) tint", ["gain"]),
        p!("offset", Color, C("none"), -INF, INF, U::None, "Offset tint"),
        p!("shadowsL", Num, N(0.0), -100.0, 100.0, U::None, "Shadow brightness (lift)", ["liftl"]),
        p!("midtonesL", Num, N(0.0), -100.0, 100.0, U::None, "Midtone brightness (gamma)", ["gammal", "midsl"]),
        p!("highlightsL", Num, N(0.0), -100.0, 100.0, U::None, "Highlight brightness (gain)", ["gainl"]),
        p!("offsetL", Num, N(0.0), -100.0, 100.0, U::None, "Offset brightness", ["offsetlevel"]),
        p!("sat", Num, N(100.0), 0.0, 400.0, U::Pct, "Saturation % after the wheels (match writes it)", ["saturation"]),
        p!("shadowPivot", Num, N(0.0), 0.0, 1.0, U::Frac, "Shadow range: lift fades out by this luma (0 = the classic full-range lift)", ["spivot"]),
        p!("highlightPivot", Num, N(1.0), 0.0, 1.0, U::Frac, "Highlight range: gain starts above this luma (1 = the classic full-range gain)", ["hpivot"]),
        ps!("tag", Str, S(""), "Label: match writes tag=match, color wb= writes tag=wb (so they can be redone)"),
    ]),
    fx!("channelmixer", ["mixer", "channels"], Native, "color", "Channel mixer: each output channel as % of the input red, green and blue", [
        p!("rr", Num, N(100.0), -200.0, 200.0, U::None, "Red from red %"),
        p!("rg", Num, N(0.0), -200.0, 200.0, U::None, "Red from green %"),
        p!("rb", Num, N(0.0), -200.0, 200.0, U::None, "Red from blue %"),
        p!("gr", Num, N(0.0), -200.0, 200.0, U::None, "Green from red %"),
        p!("gg", Num, N(100.0), -200.0, 200.0, U::None, "Green from green %"),
        p!("gb", Num, N(0.0), -200.0, 200.0, U::None, "Green from blue %"),
        p!("br", Num, N(0.0), -200.0, 200.0, U::None, "Blue from red %"),
        p!("bg", Num, N(0.0), -200.0, 200.0, U::None, "Blue from green %"),
        p!("bb", Num, N(100.0), -200.0, 200.0, U::None, "Blue from blue %"),
        ps!("mono", Bool, B(false), "Monochrome: the red row drives all channels (custom black & white)"),
    ]),
    fx!("leavecolor", ["colorpass", "keepcolor", "colorsplash"], Native, "color", "Leave color: keep one color, desaturate everything else", [
        p!("color", Color, C("#e02020"), -INF, INF, U::None, "Color to keep"),
        p!("tolerance", Num, N(0.1), 0.0, 1.0, U::Frac, "Hue tolerance"),
        p!("soft", Num, N(0.08), 0.0, 1.0, U::Frac, "Edge softness"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Desaturation of the other colors"),
    ]),
    fx!("changecolor", ["changetocolor", "colorreplace", "replacecolor"], Native, "color", "Change one color to another", [
        p!("from", Color, C("#e02020"), -INF, INF, U::None, "Color to change"),
        p!("to", Color, C("#2060ff"), -INF, INF, U::None, "New color"),
        p!("tolerance", Num, N(0.1), 0.0, 1.0, U::Frac, "Hue tolerance"),
        p!("soft", Num, N(0.08), 0.0, 1.0, U::Frac, "Edge softness"),
        ps!("mode", Enum(&["hue", "color"]), S("hue"), "hue: new hue and saturation, shading kept; color: replace the color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("secondary", ["hslsecondary", "hsl2", "qualifier", "selectivecolor"], Native, "color", "Lumetri HSL secondary: key a hue / saturation / luma range and correct only that range", [
        p!("hue", Num, N(25.0), -INF, INF, U::Deg, "Key hue center (0 red, 25 skin, 60 yellow, 120 green, 210 sky, 270 purple)"),
        p!("hueRange", Num, N(30.0), 0.0, 180.0, U::Deg, "Hue range (+/- degrees)"),
        p!("satMin", Num, N(0.1), 0.0, 1.0, U::Frac, "Minimum saturation keyed"),
        p!("lumMin", Num, N(0.05), 0.0, 1.0, U::Frac, "Minimum luma keyed"),
        p!("lumMax", Num, N(0.95), 0.0, 1.0, U::Frac, "Maximum luma keyed"),
        p!("soft", Num, N(0.15), 0.0, 1.0, U::Frac, "Key softness"),
        p!("shift", Num, N(0.0), -180.0, 180.0, U::Deg, "Hue shift of the keyed range"),
        p!("sat", Num, N(1.0), 0.0, 4.0, U::Mult, "Saturation of the keyed range"),
        p!("light", Num, N(0.0), -1.0, 1.0, U::None, "Lightness of the keyed range"),
        p!("temp", Num, N(0.0), -100.0, 100.0, U::None, "Temperature of the keyed range"),
        p!("tint", Num, N(0.0), -100.0, 100.0, U::None, "Tint of the keyed range"),
        ps!("show", Bool, B(false), "Show the key as a gray matte (to check the selection)", ["showmask"]),
        ps!("invert", Bool, B(false), "Correct everything except the keyed range"),
    ]),
    fx!("huecurves", ["huesatcurves", "huevssat", "hslcurves"], Native, "color", "Lumetri hue/saturation curves. Each point 'x,y[,width]' adds a smooth bump: x = position 0..1 (hue or luma), y = change -1..1", [
        ps!("hueSat", Str, S(""), "Hue vs saturation, e.g. '0.33,-0.6' mutes greens, '0.58,0.4' boosts sky blue"),
        ps!("hueHue", Str, S(""), "Hue vs hue (y=0.1 rotates by 36 degrees)"),
        ps!("hueLuma", Str, S(""), "Hue vs luma, e.g. '0.6,-0.3' darkens blue sky"),
        ps!("lumaSat", Str, S(""), "Luma vs saturation, e.g. '0.05,-1' removes color from the blacks"),
        ps!("satSat", Str, S(""), "Saturation vs saturation"),
        ps!("satLuma", Str, S(""), "Saturation vs luma, e.g. '0.8,-0.2' darkens the most saturated colors"),
    ]),
    fx!("photofilter", ["filter", "warmingfilter", "coolingfilter"], Native, "color", "Photo filter: tint as with a colored lens filter", [
        p!("color", Color, C("#ec8a00"), -INF, INF, U::None, "Filter color (warming #ec8a00, cooling #006dff)"),
        p!("density", Num, N(0.25), 0.0, 1.0, U::Frac, "Density"),
        ps!("preserve", Bool, B(true), "Preserve luminosity"),
    ]),
    fx!("tritone", ["cctoner", "toner"], Native, "color", "Map shadows, midtones and highlights to three colors", [
        p!("shadows", Color, C("#0b0b1a"), -INF, INF, U::None, "Shadow color"),
        p!("midtones", Color, C("#7f6a4f"), -INF, INF, U::None, "Midtone color"),
        p!("highlights", Color, C("#fff6e5"), -INF, INF, U::None, "Highlight color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("autolevels", ["autocontrast", "autocolor", "autotone", "autocorrect"], Native, "color", "Auto levels: stretch every frame to the full range (perchannel=1 also removes color casts)", [
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
        p!("clip", Num, N(0.005), 0.0, 0.2, U::Frac, "Fraction clipped at black and at white"),
        ps!("perchannel", Bool, B(false), "Per channel (auto color)"),
    ]),
    fx!("softclip", ["hdrcompression", "hdrhighlightcompression", "highlightrolloff", "rolloff"], Native, "color", "Highlight roll-off: compresses highlights above the knee instead of clipping them", [
        p!("knee", Num, N(0.75), 0.3, 1.0, U::Frac, "Where the roll-off starts"),
        p!("strength", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("filmcurve", ["scurve", "filmic"], Native, "color", "Film-style S-curve with a soft toe and shoulder", [
        p!("contrast", Num, N(0.3), 0.0, 1.0, U::Frac, "S-curve strength"),
        p!("toe", Num, N(0.1), 0.0, 0.5, U::Frac, "Shadow lift (toe)"),
        p!("shoulder", Num, N(0.1), 0.0, 0.5, U::Frac, "Highlight compression (shoulder)"),
        p!("pivot", Num, N(0.45), 0.1, 0.9, U::Frac, "Contrast pivot"),
    ]),
    fx!("halation", ["filmglow"], Native, "stylize", "Halation: a red-orange glow around bright highlights, as on film", [
        p!("threshold", Num, N(0.75), 0.0, 1.0, U::Frac, "Highlights above this glow"),
        p!("radius", Num, N(18.0), 0.0, 200.0, U::Px, "Glow radius"),
        p!("amount", Num, N(0.5), 0.0, 2.0, U::None, "Strength"),
        p!("color", Color, C("#ff4a1a"), -INF, INF, U::None, "Glow tint"),
    ]),
    fx!("legalize", ["videolimiter", "broadcastsafe", "legal"], Native, "color", "Video limiter: keep levels inside the broadcast-legal range", [
        p!("min", Num, N(0.0627), 0.0, 0.5, U::Frac, "Lowest level (16/255)"),
        p!("max", Num, N(0.9216), 0.5, 1.0, U::Frac, "Highest level (235/255)"),
        ps!("mode", Enum(&["compress", "clip"]), S("compress"), "compress: rescale the full range; clip: cut off what's outside"),
    ]),
    fx!("primaries", ["primary", "lgg", "primarybars", "primariesbars"], Native, "color", "Resolve primaries: lift / gamma / gain / offset as master (Y) and per-channel (R G B) values, contrast and pivot, saturation, hue, lum mix, temperature / tint, color boost, shadows / highlights and midtone detail", [
        p!("liftY", Num, N(0.0), -1.0, 1.0, U::None, "Lift (blacks), master: -1..1", ["lift"]),
        p!("liftR", Num, N(0.0), -1.0, 1.0, U::None, "Lift, red"),
        p!("liftG", Num, N(0.0), -1.0, 1.0, U::None, "Lift, green"),
        p!("liftB", Num, N(0.0), -1.0, 1.0, U::None, "Lift, blue"),
        p!("gammaY", Num, N(0.0), -1.0, 1.0, U::None, "Gamma (mids), master: + brighter, - darker", ["gamma"]),
        p!("gammaR", Num, N(0.0), -1.0, 1.0, U::None, "Gamma, red"),
        p!("gammaG", Num, N(0.0), -1.0, 1.0, U::None, "Gamma, green"),
        p!("gammaB", Num, N(0.0), -1.0, 1.0, U::None, "Gamma, blue"),
        p!("gainY", Num, N(1.0), 0.0, 4.0, U::Mult, "Gain (whites), master: 1 = unchanged", ["gain"]),
        p!("gainR", Num, N(1.0), 0.0, 4.0, U::Mult, "Gain, red"),
        p!("gainG", Num, N(1.0), 0.0, 4.0, U::Mult, "Gain, green"),
        p!("gainB", Num, N(1.0), 0.0, 4.0, U::Mult, "Gain, blue"),
        p!("offsetY", Num, N(0.0), -1.0, 1.0, U::None, "Offset (everything), master", ["offset"]),
        p!("offsetR", Num, N(0.0), -1.0, 1.0, U::None, "Offset, red"),
        p!("offsetG", Num, N(0.0), -1.0, 1.0, U::None, "Offset, green"),
        p!("offsetB", Num, N(0.0), -1.0, 1.0, U::None, "Offset, blue"),
        p!("contrast", Num, N(1.0), 0.0, 4.0, U::Mult, "Contrast around the pivot (1 = unchanged)"),
        p!("pivot", Num, N(0.435), 0.0, 1.0, U::Frac, "Contrast pivot"),
        p!("sat", Num, N(50.0), 0.0, 100.0, U::None, "Saturation, Resolve scale: 50 unchanged, 0 gray, 100 double", ["saturation"]),
        p!("hue", Num, N(50.0), 0.0, 100.0, U::None, "Hue rotation, Resolve scale: 50 unchanged, 0 / 100 = -/+180 degrees"),
        p!("lumMix", Num, N(100.0), 0.0, 100.0, U::None, "Lum mix: how much the master (Y) controls keep color (100) or act on R G B alike (0)"),
        p!("temp", Num, N(0.0), -4000.0, 4000.0, U::None, "Temperature, Resolve units: + warmer, - cooler"),
        p!("tint", Num, N(0.0), -100.0, 100.0, U::None, "Tint: + magenta, - green"),
        p!("boost", Num, N(0.0), -100.0, 100.0, U::None, "Color boost: saturate (+) or mute (-) only the least saturated colors", ["colorboost"]),
        p!("shadows", Num, N(0.0), -100.0, 100.0, U::None, "Shadows: lift (+) or deepen (-) the darkest tones"),
        p!("highlights", Num, N(0.0), -100.0, 100.0, U::None, "Highlights: recover (-) or brighten (+) the brightest tones"),
        p!("midDetail", Num, N(0.0), -100.0, 100.0, U::None, "Midtone detail: local contrast in the midtones (+ crisper texture, - softer skin)", ["md"]),
    ]),
    fx!("logwheels", ["logcolor", "logcontrols", "logwheel"], Native, "color", "Resolve log wheels: shadow / midtone / highlight tint and level in narrow overlapping ranges split at low and high range, plus offset, contrast and pivot (the film-style grade)", [
        p!("shadow", Color, C("none"), -INF, INF, U::None, "Shadow tint, e.g. #2a6cff40 (alpha = strength)", ["shadows"]),
        p!("midtone", Color, C("none"), -INF, INF, U::None, "Midtone tint", ["midtones", "mids"]),
        p!("highlight", Color, C("none"), -INF, INF, U::None, "Highlight tint", ["highlights"]),
        p!("offset", Color, C("none"), -INF, INF, U::None, "Offset tint (everything)"),
        p!("shadowL", Num, N(0.0), -100.0, 100.0, U::None, "Shadow level", ["shadowsl"]),
        p!("midtoneL", Num, N(0.0), -100.0, 100.0, U::None, "Midtone level", ["midtonesl", "midsl"]),
        p!("highlightL", Num, N(0.0), -100.0, 100.0, U::None, "Highlight level", ["highlightsl"]),
        p!("offsetL", Num, N(0.0), -100.0, 100.0, U::None, "Offset level"),
        p!("low", Num, N(0.333), 0.0, 1.0, U::Frac, "Low range: where shadows end", ["lowrange"]),
        p!("high", Num, N(0.55), 0.0, 1.0, U::Frac, "High range: where highlights begin", ["highrange"]),
        p!("contrast", Num, N(1.0), 0.0, 4.0, U::Mult, "Contrast around the pivot"),
        p!("pivot", Num, N(0.435), 0.0, 1.0, U::Frac, "Contrast pivot"),
    ]),
    fx!("hdrwheels", ["hdr", "hdrzones", "hdrpalette", "zones"], Native, "color", "Resolve HDR palette: exposure, saturation and tint per tonal zone (black, dark, shadow, light, highlight, specular), zones measured in stops from mid gray, plus global controls", [
        p!("blackExp", Num, N(0.0), -4.0, 4.0, U::None, "Black zone exposure (stops)"),
        p!("blackSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Black zone saturation"),
        p!("blackTint", Color, C("none"), -INF, INF, U::None, "Black zone tint"),
        p!("darkExp", Num, N(0.0), -4.0, 4.0, U::None, "Dark zone exposure (stops)"),
        p!("darkSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Dark zone saturation"),
        p!("darkTint", Color, C("none"), -INF, INF, U::None, "Dark zone tint"),
        p!("shadowExp", Num, N(0.0), -4.0, 4.0, U::None, "Shadow zone exposure (stops)"),
        p!("shadowSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Shadow zone saturation"),
        p!("shadowTint", Color, C("none"), -INF, INF, U::None, "Shadow zone tint"),
        p!("lightExp", Num, N(0.0), -4.0, 4.0, U::None, "Light zone exposure (stops)"),
        p!("lightSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Light zone saturation"),
        p!("lightTint", Color, C("none"), -INF, INF, U::None, "Light zone tint"),
        p!("highlightExp", Num, N(0.0), -4.0, 4.0, U::None, "Highlight zone exposure (stops)"),
        p!("highlightSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Highlight zone saturation"),
        p!("highlightTint", Color, C("none"), -INF, INF, U::None, "Highlight zone tint"),
        p!("specularExp", Num, N(0.0), -4.0, 4.0, U::None, "Specular zone exposure (stops)"),
        p!("specularSat", Num, N(1.0), 0.0, 2.0, U::Mult, "Specular zone saturation"),
        p!("specularTint", Color, C("none"), -INF, INF, U::None, "Specular zone tint"),
        p!("exposure", Num, N(0.0), -4.0, 4.0, U::None, "Global exposure (stops)", ["exp"]),
        p!("sat", Num, N(1.0), 0.0, 2.0, U::Mult, "Global saturation", ["saturation"]),
        p!("tint", Color, C("none"), -INF, INF, U::None, "Global tint"),
        p!("blackAt", Num, N(-4.0), -10.0, 0.0, U::None, "Black zone: below this many stops from mid gray"),
        p!("darkAt", Num, N(-2.0), -10.0, 0.0, U::None, "Dark zone: below this many stops"),
        p!("shadowAt", Num, N(-1.0), -10.0, 0.0, U::None, "Shadow zone: below this many stops"),
        p!("lightAt", Num, N(1.0), 0.0, 10.0, U::None, "Light zone: above this many stops"),
        p!("highlightAt", Num, N(2.0), 0.0, 10.0, U::None, "Highlight zone: above this many stops"),
        p!("specularAt", Num, N(3.0), 0.0, 10.0, U::None, "Specular zone: above this many stops"),
        p!("falloff", Num, N(1.0), 0.1, 4.0, U::None, "Zone falloff in stops"),
    ]),
    fx!("colorwarper", ["warper", "huesatwarp", "colorwarp", "huesatmesh"], Native, "color", "Resolve color warper: move colors to new hues and saturations with pins, and lift or lower luma by color, smoothly carrying neighboring colors along", [
        ps!("pins", Str, S(""), "Hue-saturation pins 'h,s>h,s[,r] ...': hue in degrees, saturation 0..1, optional reach (default 0.25), e.g. '35,0.55>24,0.45' moves orange toward skin, '120,0.5>95,0.35' turns green to olive"),
        ps!("luma", Str, S(""), "Chroma-luma pins 'h,s>dl[,r] ...': raise (+) or lower (-) the luma of a color, e.g. '215,0.5>-0.12' darkens sky blue"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Strength"),
    ]),
    fx!("colorslice", ["slice", "colorslices", "subtractive"], Native, "color", "Resolve color slice: hue, saturation and density (subtractive, film-like richness) per color vector: red, skin, yellow, green, cyan, blue, magenta", [
        p!("redHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Red: hue shift"),
        p!("redSat", Num, N(0.0), -100.0, 100.0, U::None, "Red: saturation"),
        p!("redDen", Num, N(0.0), -100.0, 100.0, U::None, "Red: density (+ richer and darker)"),
        p!("skinHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Skin: hue shift"),
        p!("skinSat", Num, N(0.0), -100.0, 100.0, U::None, "Skin: saturation"),
        p!("skinDen", Num, N(0.0), -100.0, 100.0, U::None, "Skin: density"),
        p!("yellowHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Yellow: hue shift"),
        p!("yellowSat", Num, N(0.0), -100.0, 100.0, U::None, "Yellow: saturation"),
        p!("yellowDen", Num, N(0.0), -100.0, 100.0, U::None, "Yellow: density"),
        p!("greenHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Green: hue shift"),
        p!("greenSat", Num, N(0.0), -100.0, 100.0, U::None, "Green: saturation"),
        p!("greenDen", Num, N(0.0), -100.0, 100.0, U::None, "Green: density"),
        p!("cyanHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Cyan: hue shift"),
        p!("cyanSat", Num, N(0.0), -100.0, 100.0, U::None, "Cyan: saturation"),
        p!("cyanDen", Num, N(0.0), -100.0, 100.0, U::None, "Cyan: density"),
        p!("blueHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Blue: hue shift"),
        p!("blueSat", Num, N(0.0), -100.0, 100.0, U::None, "Blue: saturation"),
        p!("blueDen", Num, N(0.0), -100.0, 100.0, U::None, "Blue: density"),
        p!("magentaHue", Num, N(0.0), -60.0, 60.0, U::Deg, "Magenta: hue shift"),
        p!("magentaSat", Num, N(0.0), -100.0, 100.0, U::None, "Magenta: saturation"),
        p!("magentaDen", Num, N(0.0), -100.0, 100.0, U::None, "Magenta: density"),
        p!("density", Num, N(0.0), -100.0, 100.0, U::None, "Density of every color", ["den"]),
        p!("sat", Num, N(0.0), -100.0, 100.0, U::None, "Saturation of every color", ["saturation"]),
    ]),
    fx!("cst", ["colorprofileconverter", "colorspacetransform", "colorspace", "csc"], Native, "color", "Color space transform: convert between camera log, scene linear, ACEScct, HDR and display encodings, with tone and gamut mapping (Resolve's CST)", [
        ps!("from", Enum(CST_SPACES), S("rec709"), "Input encoding and gamut", ["in", "input"]),
        ps!("to", Enum(CST_SPACES), S("rec709"), "Output encoding and gamut", ["out", "output"]),
        ps!("tonemap", Enum(&["simple", "luma", "none"]), S("simple"), "Tone mapping into the output range: simple rolls each channel off, luma rolls luminance off (keeps hue), none clips"),
        ps!("gamut", Enum(&["compress", "clip"]), S("compress"), "Gamut mapping: compress out-of-gamut colors toward neutral, or clip them"),
        p!("exposure", Num, N(0.0), -5.0, 5.0, U::None, "Exposure in stops, applied in scene linear", ["exp"]),
    ]),
    // ---- blur & sharpen
    fx!("blur", ["vrblur", "gaussian", "gaussianblur", "boxblur", "fastblur"], Native, "blur", "Gaussian blur", [
        p!("radius", Num, N(10.0), 0.0, 500.0, U::Px, "Blur radius", ["r", "amount"]),
        ps!("dir", Enum(&["both", "h", "v"]), S("both"), "Blur direction"),
    ]),
    fx!("dirblur", ["motionblurfx", "directionalblur"], Native, "blur", "Directional (motion) blur", [
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Direction"),
        p!("length", Num, N(30.0), 0.0, 1000.0, U::Px, "Blur length"),
    ]),
    fx!("zoomblur", ["radialblur", "spinblur"], Native, "blur", "Radial blur: zoom (streaks from a center) or spin (rotational)", [
        p!("amount", Num, N(0.15), 0.0, 1.0, U::None, "Strength (spin: 1 = 60 degrees)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X (fraction of frame)"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y (fraction of frame)"),
        ps!("type", Enum(&["zoom", "spin"]), S("zoom"), "Blur type"),
    ]),
    fx!("tiltshift", ["miniature"], Native, "blur", "Tilt-shift: a sharp band with blur above and below (miniature look)", [
        p!("center", Num, N(0.55), -INF, INF, U::Frac, "Band center (fraction of frame height)"),
        p!("width", Num, N(0.12), 0.0, 2.0, U::Frac, "Sharp band half-height (fraction of frame height)"),
        p!("soft", Num, N(0.25), 0.001, 2.0, U::Frac, "Distance to full blur"),
        p!("radius", Num, N(18.0), 0.0, 500.0, U::Px, "Blur radius"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Band angle"),
    ]),
    fx!("smooth", ["surfaceblur", "skinsmooth", "beauty", "bilateral", "smartblur"], Native, "blur", "Edge-preserving blur (skin smoothing, clean surfaces)", [
        p!("radius", Num, N(6.0), 0.0, 100.0, U::Px, "Radius"),
        p!("threshold", Num, N(0.08), 0.001, 1.0, U::Frac, "Edge threshold (lower keeps more detail)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("lensblur", ["bokeh", "defocus", "camerablur", "cameralensblur"], Native, "blur", "Camera lens blur with blooming bokeh highlights", [
        p!("radius", Num, N(12.0), 0.0, 300.0, U::Px, "Blur radius"),
        p!("bright", Num, N(1.5), 0.0, 10.0, U::None, "Highlight bloom"),
        p!("threshold", Num, N(0.75), 0.0, 1.0, U::Frac, "Highlight threshold"),
    ]),
    fx!("sharpen", ["vrsharpen", "unsharp"], Native, "blur", "Unsharp mask sharpening", [
        p!("amount", Num, N(1.0), 0.0, 5.0, U::None, "Amount"),
        p!("radius", Num, N(1.5), 0.5, 20.0, U::Px, "Radius"),
    ]),
    fx!("glow", ["vrglow", "bloom"], Native, "stylize", "Glow / bloom", [
        p!("radius", Num, N(24.0), 0.0, 500.0, U::Px, "Glow radius"),
        p!("intensity", Num, N(1.0), 0.0, 10.0, U::None, "Intensity"),
        p!("threshold", Num, N(0.6), 0.0, 1.0, U::Frac, "Brightness threshold"),
        p!("color", Color, C("none"), -INF, INF, U::None, "Glow tint (none = original colors)"),
    ]),
    // ---- stylize
    fx!("shadow", ["dropshadow"], Native, "stylize", "Drop shadow", [
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Shadow color"),
        p!("opacity", Num, N(0.6), 0.0, 1.0, U::Frac, "Opacity"),
        p!("angle", Num, N(135.0), -INF, INF, U::Deg, "Light angle (135 = shadow down-right)"),
        p!("distance", Num, N(12.0), 0.0, 1000.0, U::Px, "Distance"),
        p!("blur", Num, N(16.0), 0.0, 500.0, U::Px, "Softness"),
    ]),
    fx!("stroke", ["outline", "border"], Native, "stylize", "Outline around the layer's alpha", [
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Stroke color"),
        p!("width", Num, N(6.0), 0.0, 200.0, U::Px, "Stroke width"),
    ]),
    fx!("vignette", [], Native, "stylize", "Darken the frame edges", [
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Strength"),
        p!("size", Num, N(0.6), 0.0, 1.5, U::None, "Clear area size"),
        p!("soft", Num, N(0.5), 0.01, 1.0, U::None, "Softness"),
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Color"),
    ]),
    fx!("noise", ["grain", "filmgrain"], Native, "stylize", "Film grain / noise", [
        p!("amount", Num, N(0.12), 0.0, 1.0, U::Frac, "Amount"),
        ps!("mono", Bool, B(true), "Monochrome grain"),
        ps!("animated", Bool, B(true), "Re-seed every frame"),
        p!("size", Num, N(1.0), 1.0, 8.0, U::Px, "Grain size (px): larger is coarser, like faster film", ["grainsize"]),
        p!("soft", Num, N(0.0), 0.0, 1.0, U::Frac, "Grain softness", ["softness"]),
        p!("response", Num, N(0.0), 0.0, 1.0, U::Frac, "Film response: 0 even, 1 grain mostly in the midtones (less in clean blacks and whites)"),
        p!("color", Num, N(1.0), 0.0, 1.0, U::Frac, "Color grain amount when mono is off (0 = mono)", ["chroma"]),
    ]),
    fx!("pixelate", ["mosaic"], Native, "stylize", "Pixelate", [p!("size", Num, N(16.0), 1.0, 500.0, U::Px, "Block size")]),
    fx!("rgbsplit", ["vrchromaticaberrations", "chromatic", "chromaticaberration", "rgbshift"], Native, "stylize", "RGB channel split", [
        p!("amount", Num, N(6.0), 0.0, 200.0, U::Px, "Offset"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Direction"),
    ]),
    fx!("glitch", ["vrdigitalglitch", "vrglitch", "datamosh"], Native, "stylize", "Digital glitch (slice displacement + RGB split)", [
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Intensity"),
        p!("slices", Num, N(14.0), 1.0, 200.0, U::None, "Number of slices"),
        p!("speed", Num, N(12.0), 0.0, 60.0, U::Hz, "Changes per second"),
    ]),
    fx!("scanlines", ["crt"], Native, "stylize", "CRT scanlines", [
        p!("spacing", Num, N(4.0), 2.0, 50.0, U::Px, "Line spacing"),
        p!("opacity", Num, N(0.3), 0.0, 1.0, U::Frac, "Darkness"),
    ]),
    fx!("letterbox", ["cinemabars", "bars"], Native, "stylize", "Cinematic bars", [
        p!("ratio", Num, N(2.39), 1.0, 4.0, U::None, "Target aspect ratio"),
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Bar color"),
    ]),
    fx!("findedges", ["edges", "sobel", "edgedetect"], Native, "stylize", "Find edges (line-drawing look)", [
        ps!("invert", Bool, B(true), "Dark lines on white (off: bright lines on black)"),
        p!("strength", Num, N(1.0), 0.0, 10.0, U::None, "Edge strength"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend with the original"),
    ]),
    fx!("emboss", ["relief"], Native, "stylize", "Emboss", [
        p!("angle", Num, N(135.0), -INF, INF, U::Deg, "Light direction"),
        p!("relief", Num, N(2.0), 0.0, 50.0, U::Px, "Relief depth"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend with the original"),
        ps!("color", Bool, B(false), "Keep the original colors (color emboss)"),
    ]),
    fx!("halftone", ["colorhalftone", "dots", "comic"], Native, "stylize", "Halftone dots (print / comic look)", [
        p!("size", Num, N(10.0), 2.0, 200.0, U::Px, "Dot spacing"),
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Screen angle"),
        ps!("mono", Bool, B(true), "Black dots on white (off: colored dots per channel)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("strobe", ["strobelight", "flashing"], Native, "stylize", "Strobe light", [
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Flash color"),
        p!("freq", Num, N(4.0), 0.01, 60.0, U::Hz, "Flashes per second"),
        p!("duty", Num, N(0.25), 0.01, 1.0, U::Frac, "Flash length (fraction of a period)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Strength"),
        ps!("mode", Enum(&["flash", "hide"]), S("flash"), "flash: color over the layer; hide: the layer blinks off"),
    ]),
    fx!("bevel", ["bevelalpha", "bevelemboss"], Native, "stylize", "Bevel the layer's edges (text, logos)", [
        p!("depth", Num, N(6.0), 0.0, 200.0, U::Px, "Edge thickness"),
        p!("angle", Num, N(135.0), -INF, INF, U::Deg, "Light angle"),
        p!("intensity", Num, N(0.6), 0.0, 1.0, U::Frac, "Light intensity"),
        p!("light", Color, C("#ffffff"), -INF, INF, U::None, "Highlight color"),
        p!("dark", Color, C("#000000"), -INF, INF, U::None, "Shadow color"),
    ]),
    fx!("innershadow", [], Native, "stylize", "Inner shadow inside the layer's edges", [
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Shadow color"),
        p!("opacity", Num, N(0.6), 0.0, 1.0, U::Frac, "Opacity"),
        p!("angle", Num, N(135.0), -INF, INF, U::Deg, "Light angle"),
        p!("distance", Num, N(8.0), 0.0, 500.0, U::Px, "Distance"),
        p!("blur", Num, N(10.0), 0.0, 500.0, U::Px, "Softness"),
    ]),
    fx!("outerglow", ["alphaglow", "halo", "neonglow"], Native, "stylize", "Colored glow around the layer's alpha (neon text, logo halos)", [
        p!("color", Color, C("#ffdd55"), -INF, INF, U::None, "Glow color"),
        p!("opacity", Num, N(0.8), 0.0, 1.0, U::Frac, "Opacity"),
        p!("size", Num, N(20.0), 0.0, 500.0, U::Px, "Glow size"),
        p!("spread", Num, N(0.1), 0.0, 1.0, U::Frac, "Spread (harder glow)"),
    ]),
    fx!("gradient", ["ramp", "gradientramp"], Native, "generate", "Gradient overlay (blends over layer content)", [
        p!("c1", Color, C("#000000"), -INF, INF, U::None, "Start color"),
        p!("c2", Color, C("#ffffff"), -INF, INF, U::None, "End color"),
        ps!("type", Enum(&["linear", "radial"]), S("linear"), "Gradient type"),
        p!("angle", Num, N(90.0), -INF, INF, U::Deg, "Angle (linear)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity"),
    ]),
    fx!("lightleak", ["leak"], Native, "generate", "Animated warm light leaks (screen blend)", [
        p!("color", Color, C("#ff7a18"), -INF, INF, U::None, "Leak color"),
        p!("amount", Num, N(0.6), 0.0, 1.0, U::Frac, "Strength"),
        p!("speed", Num, N(0.25), 0.0, 5.0, U::None, "Drift speed"),
    ]),
    fx!("fourcolor", ["vrcolorgradients", "4color", "fourcolorgradient"], Native, "generate", "Four-color corner gradient over the layer (apply to a solid for a background)", [
        p!("tl", Color, C("#ff3b6b"), -INF, INF, U::None, "Top-left color"),
        p!("tr", Color, C("#ffb020"), -INF, INF, U::None, "Top-right color"),
        p!("bl", Color, C("#3b5bff"), -INF, INF, U::None, "Bottom-left color"),
        p!("br", Color, C("#20d0a0"), -INF, INF, U::None, "Bottom-right color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity"),
    ]),
    fx!("checker", ["checkerboard"], Native, "generate", "Checkerboard pattern over the layer", [
        p!("size", Num, N(64.0), 1.0, 5000.0, U::Px, "Square size"),
        p!("c1", Color, C("#ffffff"), -INF, INF, U::None, "First color"),
        p!("c2", Color, C("#000000"), -INF, INF, U::None, "Second color"),
        p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::None, "Pattern offset (px)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity"),
    ]),
    fx!("grid", ["gridlines"], Native, "generate", "Grid lines over the layer", [
        p!("spacing", Num, N(80.0), 2.0, 5000.0, U::Px, "Cell size"),
        p!("width", Num, N(2.0), 0.0, 200.0, U::Px, "Line width"),
        p!("color", Color, C("#ffffff80"), -INF, INF, U::None, "Line color"),
        p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::None, "Grid offset (px)"),
    ]),
    fx!("fractal", ["turbulentnoise", "vrfractalnoise", "fractalnoise", "clouds", "noisetexture"], Native, "generate", "Fractal noise texture over the layer (smoke, clouds, animated backgrounds; apply to a solid)", [
        p!("scale", Num, N(240.0), 1.0, 10000.0, U::Px, "Noise size"),
        p!("complexity", Num, N(5.0), 1.0, 10.0, U::None, "Detail octaves"),
        p!("contrast", Num, N(1.0), 0.0, 10.0, U::None, "Contrast"),
        p!("brightness", Num, N(0.0), -1.0, 1.0, U::None, "Brightness"),
        p!("speed", Num, N(0.3), -50.0, 50.0, U::None, "Evolution per second"),
        ps!("type", Enum(&["smooth", "turbulent", "ridged"]), S("smooth"), "Noise type"),
        p!("c1", Color, C("#000000"), -INF, INF, U::None, "Dark color"),
        p!("c2", Color, C("#ffffff"), -INF, INF, U::None, "Bright color"),
        p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::None, "Scroll (px, animate to drift)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity"),
    ]),
    fx!("lensflare", ["flare"], Native, "generate", "Lens flare, screen-blended over the layer (use on footage or an adjustment layer)", [
        p!("pos", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Flare center (comp px; default upper right)", ["center"]),
        p!("brightness", Num, N(1.0), 0.0, 5.0, U::None, "Brightness"),
        p!("color", Color, C("#ffd7a0"), -INF, INF, U::None, "Tint"),
        p!("rays", Num, N(10.0), 0.0, 64.0, U::None, "Number of rays"),
        p!("streak", Num, N(0.6), 0.0, 2.0, U::None, "Anamorphic streak"),
        p!("ghosts", Num, N(0.5), 0.0, 2.0, U::None, "Ghost circles toward the frame center"),
    ]),
    // ---- distort
    fx!("wave", ["wavewarp"], Native, "distort", "Wave warp", [
        p!("amp", Num, N(12.0), 0.0, 500.0, U::Px, "Amplitude"),
        p!("length", Num, N(120.0), 1.0, 5000.0, U::Px, "Wavelength"),
        p!("speed", Num, N(1.0), -50.0, 50.0, U::Hz, "Speed"),
        ps!("dir", Enum(&["h", "v"]), S("h"), "Displacement direction"),
    ]),
    fx!("twirl", ["swirl"], Native, "distort", "Twirl around a center", [
        p!("angle", Num, N(90.0), -INF, INF, U::Deg, "Twist amount"),
        p!("radius", Num, N(0.4), 0.0, 2.0, U::Frac, "Radius (fraction of frame height)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
    ]),
    fx!("bulge", ["pinch", "fisheye"], Native, "distort", "Bulge (+) / pinch (-)", [
        p!("amount", Num, N(0.5), -1.0, 1.0, U::None, "Strength"),
        p!("radius", Num, N(0.4), 0.0, 2.0, U::Frac, "Radius (fraction of frame height)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
    ]),
    fx!("mirror", [], Native, "distort", "Mirror half of the frame", [ps!("axis", Enum(&["h", "v", "both"]), S("h"), "Mirror axis")]),
    fx!("kaleido", ["kaleidoscope"], Native, "distort", "Kaleidoscope", [
        p!("segments", Num, N(6.0), 2.0, 64.0, U::None, "Segments"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Rotation"),
    ]),
    fx!("flip", [], Native, "distort", "Flip horizontally / vertically", [ps!("h", Bool, B(true), "Flip horizontally"), ps!("v", Bool, B(false), "Flip vertically")]),
    fx!("warpstab", ["warpstabilizer", "warpstabilizervfx", "stabilizer"], Native, "distort", "Warp Stabilizer: smooths (or locks) the camera of a shaky shot from its analysis; add it with `stabilize <clip>`, then change smoothness, method and framing here", [
        ps!("smooth", Num, N(50.0), "Smoothness % (50 = about a one-second smoothing; higher is smoother)", ["smoothness"]),
        ps!("method", Enum(&["position", "similarity", "perspective"]), S("similarity"), "Method: position only, position + scale + rotation, or perspective"),
        ps!("result", Enum(&["smooth", "nomotion"]), S("smooth"), "Result: smooth motion, or no motion (a locked-off camera)"),
        ps!("framing", Enum(&["stabilize", "crop", "autoscale", "fill"]), S("autoscale"), "Framing: stabilize only (edges show), crop, crop + auto-scale, or fill the edges with a blurred copy"),
        ps!("maxscale", Num, N(150.0), "Largest auto-scale %", ["maximumscale"]),
        ps!("scale", Num, N(100.0), "Additional scale %", ["additionalscale"]),
        ps!("key", Str, S(""), "The analysis it uses (written by `stabilize`)"),
    ]),
    fx!("crop", [], Native, "distort", "Crop layer edges (fractions of the layer)", [
        p!("l", Num, N(0.0), 0.0, 1.0, U::Frac, "Left", ["left"]),
        p!("t", Num, N(0.0), 0.0, 1.0, U::Frac, "Top", ["top"]),
        p!("r", Num, N(0.0), 0.0, 1.0, U::Frac, "Right", ["right"]),
        p!("b", Num, N(0.0), 0.0, 1.0, U::Frac, "Bottom", ["bottom"]),
        p!("soft", Num, N(0.0), 0.0, 500.0, U::Px, "Edge feather"),
    ]),
    fx!("cornerpin", ["pin", "perspective"], Native, "distort", "Pin the layer corners to comp points (screen replacement)", [
        p!("tl", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Top-left corner (comp px)"),
        p!("tr", Vec2, V(1920.0, 0.0), -INF, INF, U::Px, "Top-right corner"),
        p!("br", Vec2, V(1920.0, 1080.0), -INF, INF, U::Px, "Bottom-right corner"),
        p!("bl", Vec2, V(0.0, 1080.0), -INF, INF, U::Px, "Bottom-left corner"),
    ]),
    fx!("transform", ["xform"], Native, "distort", "Transform inside the effect stack (applies after the effects above it: shakes and pulses on top of motion)", [
        p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::None, "Position offset (px)", ["pos", "position"]),
        p!("scale", Vec2, V(1.0, 1.0), -100.0, 100.0, U::Mult, "Scale"),
        p!("rot", Num, N(0.0), -INF, INF, U::Deg, "Rotation", ["rotation"]),
        p!("skew", Num, N(0.0), -85.0, 85.0, U::Deg, "Skew"),
        p!("anchor", Vec2, V(0.5, 0.5), -INF, INF, U::Frac, "Pivot as a fraction of the layer's box"),
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity"),
    ]),
    fx!("offset", ["wrap", "scroll"], Native, "distort", "Offset: shift the image with wrap-around (seamless scrolling)", [
        p!("x", Num, N(0.0), -INF, INF, U::Px, "Horizontal shift"),
        p!("y", Num, N(0.0), -INF, INF, U::Px, "Vertical shift"),
        p!("blend", Num, N(0.0), 0.0, 1.0, U::Frac, "Blend with the original"),
    ]),
    fx!("polar", ["polarcoordinates", "littleplanet"], Native, "distort", "Polar coordinates (rect to polar = 'little planet', or back)", [
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Interpolation"),
        ps!("mode", Enum(&["topolar", "torect"]), S("topolar"), "Conversion"),
    ]),
    fx!("ripple", ["waterripple", "rings"], Native, "distort", "Concentric ripples", [
        p!("amp", Num, N(8.0), 0.0, 500.0, U::Px, "Amplitude"),
        p!("length", Num, N(60.0), 1.0, 5000.0, U::Px, "Wavelength"),
        p!("speed", Num, N(1.0), -50.0, 50.0, U::Hz, "Speed"),
        p!("radius", Num, N(0.8), 0.0, 4.0, U::Frac, "Fade-out radius (fraction of frame height)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
    ]),
    fx!("lens", ["lensdistortion", "barrel", "optics", "opticscompensation", "lenscorrection"], Native, "distort", "Lens distortion: barrel (+) or pincushion (-); negative removes action-cam curvature", [
        p!("amount", Num, N(0.25), -1.0, 1.0, U::None, "Curvature"),
        p!("zoom", Num, N(1.0), 0.1, 10.0, U::Mult, "Zoom (hide the edges)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
    ]),
    fx!("turbulence", ["turbulentdisplace", "displace", "warpnoise"], Native, "distort", "Turbulent displace: organic wobble, heat haze, liquid", [
        p!("amount", Num, N(20.0), 0.0, 1000.0, U::Px, "Displacement"),
        p!("size", Num, N(120.0), 1.0, 5000.0, U::Px, "Noise size"),
        p!("complexity", Num, N(3.0), 1.0, 8.0, U::None, "Detail octaves"),
        p!("speed", Num, N(0.5), -50.0, 50.0, U::None, "Evolution per second"),
    ]),
    fx!("tile", ["motiontile", "repeat"], Native, "distort", "Motion tile: repeat the layer to fill a larger area (mirror for seamless edges)", [
        p!("outW", Num, N(3.0), 1.0, 20.0, U::Mult, "Output width (x the layer's width)"),
        p!("outH", Num, N(3.0), 1.0, 20.0, U::Mult, "Output height (x the layer's height)"),
        p!("tileW", Num, N(1.0), 0.05, 10.0, U::Frac, "Tile width (fraction of the layer)"),
        p!("tileH", Num, N(1.0), 0.05, 10.0, U::Frac, "Tile height (fraction of the layer)"),
        ps!("mirror", Bool, B(false), "Mirror edges"),
        p!("phase", Vec2, V(0.0, 0.0), -INF, INF, U::None, "Scroll the tiles (px)"),
    ]),
    // ---- keying
    fx!("chromakey", ["colorkey", "greenscreen", "keylight", "key"], Native, "keying", "Remove a key color (green screen)", [
        p!("color", Color, C("#00ff00"), -INF, INF, U::None, "Key color"),
        p!("similarity", Num, N(0.35), 0.0, 1.0, U::Frac, "Tolerance"),
        p!("smooth", Num, N(0.12), 0.0, 1.0, U::Frac, "Edge softness"),
        p!("spill", Num, N(0.6), 0.0, 1.0, U::Frac, "Spill suppression"),
        ps!("auto", Bool, B(false), "Sample the backdrop color from the frame's edges instead of `color` (color=auto)"),
        p!("clipBlack", Num, N(0.0), 0.0, 1.0, U::Frac, "Matte levels: alpha below this becomes fully transparent (cleans the backdrop)"),
        p!("clipWhite", Num, N(1.0), 0.0, 1.0, U::Frac, "Matte levels: alpha above this becomes fully opaque (fills holes in the subject)"),
        p!("edge", Num, N(0.0), 0.0, 50.0, U::Px, "Blur the matte edge (px)", ["edgeblur"]),
    ]),
    fx!("lightwrap", [], Native, "keying", "Light wrap: the background's light bleeding onto a keyed subject's edge (pick color from the background)", [
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Background light color (preview pick=x,y on the background)"),
        p!("width", Num, N(12.0), 0.0, 200.0, U::Px, "How far the light reaches in from the edge"),
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Strength"),
    ]),
    fx!("matteclean", ["despeckle", "cleanmatte"], Native, "keying", "Clean a key: remove specks and fill pinholes in the alpha", [
        p!("size", Num, N(2.0), 0.0, 50.0, U::Px, "Largest speck / hole removed (px)"),
        p!("soft", Num, N(0.5), 0.0, 20.0, U::Px, "Edge softening after cleaning (px)"),
    ]),
    fx!("lumakey", [], Native, "keying", "Key out dark (or bright) areas", [
        p!("threshold", Num, N(0.1), 0.0, 1.0, U::Frac, "Luma threshold"),
        p!("smooth", Num, N(0.1), 0.0, 1.0, U::Frac, "Softness"),
        ps!("invert", Bool, B(false), "Key out bright areas instead"),
    ]),
    fx!("choke", ["matterchoke", "simplechoker", "erode", "mattechoker"], Native, "keying", "Matte choker: shrink (+) or spread (-) the alpha edge after a key", [
        p!("amount", Num, N(2.0), -100.0, 100.0, U::Px, "Choke amount"),
        p!("soft", Num, N(1.0), 0.0, 100.0, U::Px, "Edge softness"),
    ]),
    fx!("spill", ["spillsuppress", "despill", "spillsuppressor"], Native, "keying", "Spill suppressor: remove green/blue spill from edges after a key", [
        p!("color", Color, C("#00ff00"), -INF, INF, U::None, "Key color"),
        p!("amount", Num, N(0.7), 0.0, 1.0, U::Frac, "Suppression"),
    ]),
    // ---- transition effects (animate completion 0 -> 100, any layer)
    fx!("linearwipe", [], Native, "transition", "Linear wipe: hides the layer along a line (animate completion 0->100)", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("angle", Num, N(90.0), -INF, INF, U::Deg, "Wipe angle (90 = from the left)"),
        p!("feather", Num, N(0.0), 0.0, 5000.0, U::Px, "Edge feather"),
    ]),
    fx!("radialwipe", ["clockwipefx"], Native, "transition", "Radial wipe: clock-hand reveal around a center", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("start", Num, N(0.0), -INF, INF, U::Deg, "Start angle (0 = 12 o'clock)"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
        ps!("dir", Enum(&["cw", "ccw", "both"]), S("cw"), "Direction"),
        p!("feather", Num, N(0.0), 0.0, 180.0, U::Deg, "Edge feather (degrees)"),
    ]),
    fx!("iriswipe", ["circlewipe"], Native, "transition", "Iris wipe: a circle closes onto the center (invert opens from the center)", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("cx", Num, N(0.5), -INF, INF, U::Frac, "Center X"),
        p!("cy", Num, N(0.5), -INF, INF, U::Frac, "Center Y"),
        p!("feather", Num, N(0.0), 0.0, 5000.0, U::Px, "Edge feather"),
        ps!("invert", Bool, B(false), "Hide from the center outward"),
    ]),
    fx!("blockdissolve", ["dissolveblocks"], Native, "transition", "Block dissolve: the layer disappears in random blocks", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("size", Num, N(16.0), 1.0, 2000.0, U::Px, "Block size"),
        p!("soft", Num, N(0.0), 0.0, 1.0, U::Frac, "Softness"),
    ]),
    fx!("venetianblinds", ["blindsfx", "stripes"], Native, "transition", "Venetian blinds wipe", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Stripe angle"),
        p!("width", Num, N(40.0), 1.0, 5000.0, U::Px, "Stripe width"),
        p!("feather", Num, N(0.0), 0.0, 500.0, U::Px, "Edge feather"),
    ]),
    fx!("gradientwipe", ["imagewipe", "ccimagewipe", "lumawipefx"], Native, "transition", "Gradient wipe: dark areas disappear first (by the layer's own luminance)", [
        ps!("map", Str, S(""), "Gradient layer (id or name; empty = this layer's own brightness): After Effects' Gradient Wipe / CC Image Wipe layer", ["gradient"]),
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("soft", Num, N(0.1), 0.0, 1.0, U::Frac, "Softness"),
        ps!("invert", Bool, B(false), "Bright areas first"),
    ]),
    // ---- time (evaluated by the compositor)
    fx!("posterizetime", ["framerate", "choppy", "stutter", "lowfps"], Native, "time", "Posterize time: the layer updates at a lower frame rate (stop-motion look)", [ps!("fps", Num, N(12.0), "Frame rate")]),
    fx!("echo", ["trails", "timeecho", "ghosting"], Native, "time", "Echo: trails of the layer's earlier frames", [
        ps!("time", Num, N(0.05), "Seconds between echoes (negative = future frames)"),
        ps!("count", Num, N(4.0), "Number of echoes (1-16)"),
        ps!("decay", Num, N(0.6), "Opacity multiplier per echo"),
        ps!("mode", Enum(&["behind", "front", "add", "screen"]), S("behind"), "How the echoes combine"),
    ]),
    // ---- ffmpeg-engine (decode-time, media clips only)
    // ---- After Effects: color correction
    fx!("blackandwhite", ["bwmixer", "blackwhitemixer"], Native, "color", "Black & White with a gray mix per color (After Effects / Photoshop Black & White), optionally tinted", [
        p!("reds", Num, N(40.0), -200.0, 300.0, U::Pct, "Gray of reds %"),
        p!("yellows", Num, N(60.0), -200.0, 300.0, U::Pct, "Gray of yellows %"),
        p!("greens", Num, N(40.0), -200.0, 300.0, U::Pct, "Gray of greens %"),
        p!("cyans", Num, N(60.0), -200.0, 300.0, U::Pct, "Gray of cyans %"),
        p!("blues", Num, N(20.0), -200.0, 300.0, U::Pct, "Gray of blues %"),
        p!("magentas", Num, N(80.0), -200.0, 300.0, U::Pct, "Gray of magentas %"),
        p!("tint", Color, C("none"), -INF, INF, U::None, "Tint color (none = neutral gray)", ["tintcolor"]),
    ]),
    fx!("colorbalance", ["colourbalance"], Native, "color", "Color Balance: push shadows, midtones and highlights toward red, green or blue", [
        p!("shadowR", Num, N(0.0), -100.0, 100.0, U::None, "Shadow red balance"),
        p!("shadowG", Num, N(0.0), -100.0, 100.0, U::None, "Shadow green balance"),
        p!("shadowB", Num, N(0.0), -100.0, 100.0, U::None, "Shadow blue balance"),
        p!("midR", Num, N(0.0), -100.0, 100.0, U::None, "Midtone red balance"),
        p!("midG", Num, N(0.0), -100.0, 100.0, U::None, "Midtone green balance"),
        p!("midB", Num, N(0.0), -100.0, 100.0, U::None, "Midtone blue balance"),
        p!("hiR", Num, N(0.0), -100.0, 100.0, U::None, "Highlight red balance"),
        p!("hiG", Num, N(0.0), -100.0, 100.0, U::None, "Highlight green balance"),
        p!("hiB", Num, N(0.0), -100.0, 100.0, U::None, "Highlight blue balance"),
        ps!("preserve", Bool, B(true), "Preserve luminosity", ["preserveluminosity"]),
    ]),
    fx!("colorama", ["gradientmap", "cyclecolors"], Native, "color", "Colorama: maps a channel through a cycling palette (thermal and psychedelic looks, gradient maps; animate phase to cycle)", [
        ps!("input", Enum(&["luma", "hue", "lightness", "saturation", "red", "green", "blue", "alpha"]), S("luma"), "Input phase from"),
        p!("phase", Num, N(0.0), -INF, INF, U::Deg, "Phase shift (animate to cycle the colors)", ["phaseshift"]),
        p!("cycles", Num, N(1.0), 0.0, 100.0, U::None, "Palette repeats over the input range", ["cyclerepetitions"]),
        ps!("palette", Enum(&["rainbow", "fire", "ice", "golden", "neon", "thermal", "custom"]), S("rainbow"), "Output cycle"),
        p!("c1", Color, C("#000000"), -INF, INF, U::None, "Custom palette first color"),
        p!("c2", Color, C("#ff6a00"), -INF, INF, U::None, "Custom palette middle color"),
        p!("c3", Color, C("#ffffff"), -INF, INF, U::None, "Custom palette last color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount (0 = the original)"),
    ]),
    fx!("equalize", ["histogramequalize", "equalise"], Native, "color", "Equalize: spreads brightness evenly over the range (histogram equalization)", [
        ps!("mode", Enum(&["brightness", "rgb"]), S("brightness"), "By brightness, or per channel"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount to equalize"),
    ]),
    fx!("gammapedestalgain", ["gpg", "pedestal"], Native, "color", "Gamma / Pedestal / Gain per channel", [
        p!("rGamma", Num, N(1.0), 0.1, 10.0, U::None, "Red gamma"),
        p!("gGamma", Num, N(1.0), 0.1, 10.0, U::None, "Green gamma"),
        p!("bGamma", Num, N(1.0), 0.1, 10.0, U::None, "Blue gamma"),
        p!("rPedestal", Num, N(0.0), -1.0, 1.0, U::None, "Red pedestal (black level)"),
        p!("gPedestal", Num, N(0.0), -1.0, 1.0, U::None, "Green pedestal"),
        p!("bPedestal", Num, N(0.0), -1.0, 1.0, U::None, "Blue pedestal"),
        p!("rGain", Num, N(1.0), 0.0, 4.0, U::None, "Red gain"),
        p!("gGain", Num, N(1.0), 0.0, 4.0, U::None, "Green gain"),
        p!("bGain", Num, N(1.0), 0.0, 4.0, U::None, "Blue gain"),
    ]),
    fx!("shadowhighlight", ["shadowshighlights", "shadowhighlights", "shadowsandhighlights"], Native, "color", "Shadow/Highlight: opens up dark areas and recovers bright ones by their local brightness (backlit subjects)", [
        p!("shadows", Num, N(35.0), 0.0, 100.0, U::Pct, "Shadow amount %", ["shadowamount"]),
        p!("highlights", Num, N(0.0), 0.0, 100.0, U::Pct, "Highlight amount %", ["highlightamount"]),
        p!("radius", Num, N(30.0), 1.0, 500.0, U::Px, "Radius of the local brightness (px)"),
        p!("tonal", Num, N(50.0), 1.0, 100.0, U::Pct, "Tonal width % (how far into the midtones)", ["tonalwidth"]),
    ]),
    fx!("cineon", ["cineonconverter", "logtolin"], Native, "color", "Cineon converter: 10-bit log film scans to linear video (or back)", [
        ps!("mode", Enum(&["logtolin", "lintolog"]), S("logtolin"), "Conversion"),
        p!("black", Num, N(95.0), 0.0, 1023.0, U::None, "10-bit black point", ["blackpoint"]),
        p!("white", Num, N(685.0), 0.0, 1023.0, U::None, "10-bit white point", ["whitepoint"]),
        p!("gamma", Num, N(1.7), 0.1, 5.0, U::None, "Gamma"),
    ]),
    // ---- After Effects: channel
    fx!("setchannels", ["setchannel", "shiftchannels", "shiftchannel", "channelshift"], Native, "channel", "Set / Shift Channels: takes each output channel from any input channel", [
        ps!("red", Enum(CHANNEL_SRC), S("red"), "Red from"),
        ps!("green", Enum(CHANNEL_SRC), S("green"), "Green from"),
        ps!("blue", Enum(CHANNEL_SRC), S("blue"), "Blue from"),
        ps!("alpha", Enum(CHANNEL_SRC), S("alpha"), "Alpha from"),
    ]),
    fx!("minimax", ["minmax", "dilate"], Native, "channel", "Minimax: spreads the brightest (max) or darkest (min) value over a radius, per channel", [
        ps!("op", Enum(&["max", "min", "maxmin", "minmax"]), S("max"), "Operation (maxmin = grow, then shrink)", ["operation"]),
        p!("radius", Num, N(2.0), 0.0, 100.0, U::Px, "Radius px"),
        ps!("channel", Enum(&["rgba", "rgb", "alpha", "red", "green", "blue"]), S("rgba"), "Channels"),
    ]),
    fx!("arithmetic", [], Native, "channel", "Arithmetic: combines each channel with a constant (and, or, xor, add, subtract, multiply, difference, min, max, screen)", [
        ps!("op", Enum(&["add", "subtract", "multiply", "screen", "difference", "min", "max", "and", "or", "xor"]), S("add"), "Operator", ["operator"]),
        p!("r", Num, N(0.0), 0.0, 255.0, U::None, "Red value (0-255)", ["redvalue"]),
        p!("g", Num, N(0.0), 0.0, 255.0, U::None, "Green value (0-255)", ["greenvalue"]),
        p!("b", Num, N(0.0), 0.0, 255.0, U::None, "Blue value (0-255)", ["bluevalue"]),
    ]),
    fx!("unmult", ["removeblack", "unmultiply", "knockoutblack"], Native, "channel", "Unmult: black becomes transparent and bright stays (flares, fire, light leaks and particles shot on black), without changing the blend mode", [
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("removecolormatting", ["unpremultiply", "dematte"], Native, "channel", "Remove Color Matting: undoes a background color premultiplied into semi-transparent edges", [
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Background color the footage was matted with", ["background"]),
    ]),
    fx!("solidcomposite", ["solidbg"], Native, "channel", "Solid Composite: the layer over a solid color", [
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Solid color"),
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Solid opacity"),
        p!("source", Num, N(1.0), 0.0, 1.0, U::Frac, "Source opacity", ["sourceopacity"]),
    ]),
    // ---- After Effects: keying
    fx!("colorrange", ["colorrangekey"], Native, "keying", "Color Range key: removes colors near a key color (uneven or multicolored screens)", [
        p!("color", Color, C("#00ff00"), -INF, INF, U::None, "Key color"),
        ps!("space", Enum(&["lab", "yuv", "rgb"]), S("lab"), "Color space"),
        p!("range", Num, N(0.15), 0.0, 1.0, U::Frac, "Range keyed out"),
        p!("soft", Num, N(0.08), 0.0, 1.0, U::Frac, "Edge softness", ["fuzziness"]),
    ]),
    fx!("extract", ["extractkey", "luminancekey"], Native, "keying", "Extract: keeps the pixels inside a brightness (or channel) range, with soft edges", [
        ps!("channel", Enum(&["luma", "red", "green", "blue", "alpha"]), S("luma"), "Channel"),
        p!("black", Num, N(0.0), 0.0, 1.0, U::Frac, "Black point: darker is removed", ["blackpoint"]),
        p!("white", Num, N(1.0), 0.0, 1.0, U::Frac, "White point: brighter is removed", ["whitepoint"]),
        p!("softBlack", Num, N(0.0), 0.0, 1.0, U::Frac, "Black softness"),
        p!("softWhite", Num, N(0.0), 0.0, 1.0, U::Frac, "White softness"),
        ps!("invert", Bool, B(false), "Invert"),
    ]),
    fx!("linearkey", ["linearcolorkey"], Native, "keying", "Linear Color Key: removes (or keeps only) a color by RGB, hue or chroma distance", [
        p!("color", Color, C("#00ff00"), -INF, INF, U::None, "Key color"),
        ps!("match", Enum(&["rgb", "hue", "chroma"]), S("rgb"), "Match colors by"),
        p!("tolerance", Num, N(0.1), 0.0, 1.0, U::Frac, "Matching tolerance"),
        p!("soft", Num, N(0.1), 0.0, 1.0, U::Frac, "Matching softness"),
        ps!("mode", Enum(&["key", "keep"]), S("key"), "Key out the color, or keep only it"),
    ]),
    // ---- After Effects: noise & grain
    fx!("median", ["medianfilter"], Native, "noise", "Median: each pixel becomes the median of its neighbors (removes specks; a watercolor look at large radii)", [p!("radius", Num, N(2.0), 0.0, 12.0, U::Px, "Radius px")]),
    fx!("dust", ["dustscratches", "dustandscratches", "despot"], Native, "noise", "Dust & Scratches: removes small specks that differ from their surroundings more than the threshold", [
        p!("radius", Num, N(2.0), 1.0, 12.0, U::Px, "Radius px"),
        p!("threshold", Num, N(0.1), 0.0, 1.0, U::Frac, "Threshold"),
    ]),
    fx!("noisealpha", [], Native, "noise", "Noise Alpha: random transparency noise (dissolving, dusty edges)", [
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Amount"),
        p!("size", Num, N(1.0), 1.0, 500.0, U::Px, "Grain size px"),
        ps!("animated", Bool, B(true), "New noise every frame"),
    ]),
    fx!("noisehls", ["noisehlsauto"], Native, "noise", "Noise HLS: random noise in hue, lightness and saturation", [
        p!("hue", Num, N(0.0), 0.0, 100.0, U::Pct, "Hue noise %"),
        p!("lightness", Num, N(10.0), 0.0, 100.0, U::Pct, "Lightness noise %"),
        p!("saturation", Num, N(0.0), 0.0, 100.0, U::Pct, "Saturation noise %"),
        p!("size", Num, N(1.0), 1.0, 500.0, U::Px, "Grain size px"),
        ps!("animated", Bool, B(true), "New noise every frame"),
    ]),
    fx!("removegrain", ["vrdenoise", "degrain", "reducegrain"], Native, "noise", "Remove Grain: edge-preserving noise reduction on the picture", [
        p!("strength", Num, N(0.5), 0.0, 1.0, U::Frac, "Strength"),
        p!("radius", Num, N(2.5), 0.5, 20.0, U::Px, "Radius px"),
    ]),
    // ---- After Effects: blur
    fx!("channelblur", [], Native, "blur", "Channel Blur: blurs red, green, blue and alpha by different amounts", [
        p!("red", Num, N(0.0), 0.0, 500.0, U::Px, "Red blur px"),
        p!("green", Num, N(0.0), 0.0, 500.0, U::Px, "Green blur px"),
        p!("blue", Num, N(0.0), 0.0, 500.0, U::Px, "Blue blur px"),
        p!("alpha", Num, N(0.0), 0.0, 500.0, U::Px, "Alpha blur px"),
    ]),
    fx!("compoundblur", ["variableblur"], Native, "blur", "Compound Blur: blur that grows with the layer's own brightness (or inverted)", [
        ps!("map", Str, S(""), "Blur layer (id or name; empty = this layer's own brightness)", ["blurlayer"]),
        p!("max", Num, N(20.0), 0.0, 500.0, U::Px, "Maximum blur px", ["maxblur"]),
        ps!("invert", Bool, B(false), "Blur the dark parts instead"),
    ]),
    fx!("vectorblur", ["ccvectorblur"], Native, "blur", "Vector Blur: streaks along the layer's own contours (brushed, flowing looks)", [
        p!("amount", Num, N(10.0), 0.0, 500.0, U::Px, "Amount px"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Angle offset", ["angleoffset"]),
    ]),
    fx!("crossblur", ["cccrossblur"], Native, "blur", "Cross Blur: separate horizontal and vertical blur", [
        p!("radiusX", Num, N(20.0), 0.0, 1000.0, U::Px, "Horizontal radius px"),
        p!("radiusY", Num, N(0.0), 0.0, 1000.0, U::Px, "Vertical radius px"),
    ]),
    // ---- After Effects: distort
    fx!("spherize", [], Native, "distort", "Spherize: wraps the picture around a sphere bulging out (or in, negative)", [
        p!("amount", Num, N(0.5), -1.0, 1.0, U::None, "Amount (negative pinches)"),
        p!("radius", Num, N(300.0), 1.0, 1e5, U::Px, "Radius px"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
    ]),
    fx!("magnify", ["magnifier", "loupe"], Native, "distort", "Magnify: a magnifying glass over part of the picture", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("size", Num, N(200.0), 1.0, 1e5, U::Px, "Radius px"),
        p!("mag", Num, N(200.0), 100.0, 2000.0, U::Pct, "Magnification %", ["magnification"]),
        ps!("shape", Enum(&["circle", "square"]), S("circle"), "Shape"),
        p!("feather", Num, N(0.0), 0.0, 1000.0, U::Px, "Edge feather px"),
        p!("border", Num, N(0.0), 0.0, 200.0, U::Px, "Border width px"),
        p!("borderColor", Color, C("#ffffff"), -INF, INF, U::None, "Border color"),
    ]),
    fx!("warp", ["photoshopwarp", "warpstyle", "textwarp"], Native, "distort", "Warp styles like Photoshop / After Effects Warp: arc, arc upper/lower, arch, bulge, shell, flag, wave, fish, rise, fisheye, inflate, squeeze, twist", [
        ps!("style", Enum(WARP_STYLES), S("arc"), "Warp style"),
        p!("bend", Num, N(50.0), -100.0, 100.0, U::None, "Bend"),
        p!("hdist", Num, N(0.0), -100.0, 100.0, U::None, "Horizontal distortion", ["horizontaldistortion"]),
        p!("vdist", Num, N(0.0), -100.0, 100.0, U::None, "Vertical distortion", ["verticaldistortion"]),
        ps!("axis", Enum(&["h", "v"]), S("h"), "Horizontal or vertical warp"),
    ]),
    fx!("split", ["ccsplit", "zipper"], Native, "distort", "Split: pulls the layer apart along a line, like a zipper (animate split)", [
        p!("p1", Vec2, V(0.5, 0.15), -INF, INF, U::Frac, "Point A (fractions of the layer)"),
        p!("p2", Vec2, V(0.5, 0.85), -INF, INF, U::Frac, "Point B (fractions of the layer)"),
        p!("split", Num, N(50.0), 0.0, 1e5, U::Px, "Opening px"),
    ]),
    fx!("pageturn", ["ccpageturn", "pagecurl", "pagepeel"], Native, "distort", "Page Turn: curls the layer over like a turning page (animate fold from a corner across)", [
        p!("fold", Vec2, V(0.85, 0.85), -INF, INF, U::Frac, "Fold position (fractions of the layer)", ["foldposition"]),
        p!("direction", Num, N(45.0), -INF, INF, U::Deg, "Fold direction (toward the part that curls)", ["folddirection"]),
        p!("radius", Num, N(60.0), 1.0, 5000.0, U::Px, "Fold radius px", ["foldradius"]),
        p!("backColor", Color, C("#f2f2f2"), -INF, INF, U::None, "Back page color"),
        p!("backOpacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Back page color opacity (0 shows the page through)"),
        ps!("light", Bool, B(true), "Shade the curl"),
    ]),
    fx!("cylinder", ["cccylinder"], Native, "distort", "Cylinder: wraps the layer around a turning 3D cylinder (animate rotation)", [
        p!("rotation", Num, N(0.0), -INF, INF, U::Deg, "Rotation around the axis", ["roty"]),
        p!("radius", Num, N(0.5), 0.05, 4.0, U::None, "Radius as a share of the layer width"),
        ps!("light", Bool, B(true), "Shade it"),
        p!("lightAngle", Num, N(-45.0), -INF, INF, U::Deg, "Light direction"),
    ]),
    fx!("sphere", ["ccsphere", "globe"], Native, "distort", "Sphere: wraps the layer around a lit 3D sphere (globes, planets, balls; animate rotY to spin it)", [
        p!("radius", Num, N(300.0), 1.0, 1e5, U::Px, "Radius px"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)", ["offset"]),
        p!("rotX", Num, N(0.0), -INF, INF, U::Deg, "Rotation X"),
        p!("rotY", Num, N(0.0), -INF, INF, U::Deg, "Rotation Y (spin)"),
        p!("rotZ", Num, N(0.0), -INF, INF, U::Deg, "Rotation Z"),
        ps!("light", Bool, B(true), "Light it"),
        p!("lightAngle", Num, N(-45.0), -INF, INF, U::Deg, "Light direction"),
        p!("lightHeight", Num, N(45.0), -90.0, 90.0, U::Deg, "Light height"),
        p!("ambient", Num, N(0.25), 0.0, 1.0, U::Frac, "Ambient light"),
        p!("specular", Num, N(0.4), 0.0, 4.0, U::None, "Specular highlight"),
    ]),
    fx!("tiler", ["cctiler"], Native, "distort", "Tiler: scales the layer down and repeats it to fill its box", [
        p!("scale", Num, N(50.0), 1.0, 100.0, U::Pct, "Tile scale %"),
        p!("center", Vec2, V(0.5, 0.5), -INF, INF, U::Frac, "Center (fractions of the layer)"),
    ]),
    fx!("flomotion", ["ccflomotion"], Native, "distort", "Flo Motion: pinches or pushes the picture around two knots", [
        p!("knot1", Vec2, V(0.3, 0.5), -INF, INF, U::Frac, "Knot 1 (fractions of the layer)"),
        p!("amount1", Num, N(0.5), -2.0, 2.0, U::None, "Knot 1 amount (+ pinch, - push)"),
        p!("knot2", Vec2, V(0.7, 0.5), -INF, INF, U::Frac, "Knot 2"),
        p!("amount2", Num, N(-0.5), -2.0, 2.0, U::None, "Knot 2 amount"),
        p!("size", Num, N(0.35), 0.01, 4.0, U::None, "Reach (share of the layer)"),
    ]),
    fx!("puppet", ["puppetpin", "pinwarp", "puppettool"], Native, "distort", "Puppet pins: pin points of the layer, then move them (keyframe d1..d8) to bend it like a puppet; the rest follows rigidly", [
        ps!("pins", Str, S(".5,.15 .5,.5 .5,.85"), "Pin rest positions 'x,y x,y ...' as fractions of the layer (up to 8)", ["rest"]),
        p!("d1", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 1 move (px)"),
        p!("d2", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 2 move (px)"),
        p!("d3", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 3 move (px)"),
        p!("d4", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 4 move (px)"),
        p!("d5", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 5 move (px)"),
        p!("d6", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 6 move (px)"),
        p!("d7", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 7 move (px)"),
        p!("d8", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Pin 8 move (px)"),
        ps!("mode", Enum(&["rigid", "similar"]), S("rigid"), "Rigid keeps shapes; similar lets parts scale", ["stiffness"]),
    ]),
    fx!("displacemap", ["displacementmap", "displacement"], Native, "distort", "Displacement: shifts pixels by the layer's own brightness or channel, or by fractal noise (heat haze, glass, glitches)", [
        ps!("map", Str, S(""), "Displacement map layer (id or name; empty = this layer itself), read where it sits in the comp", ["maplayer"]),
        ps!("by", Enum(&["luma", "red", "green", "blue", "alpha", "noise"]), S("luma"), "Displace by"),
        p!("h", Num, N(20.0), -1e4, 1e4, U::Px, "Maximum horizontal shift px", ["maxh", "horizontal"]),
        p!("v", Num, N(20.0), -1e4, 1e4, U::Px, "Maximum vertical shift px", ["maxv", "vertical"]),
        p!("scale", Num, N(120.0), 1.0, 1e5, U::Px, "Noise size px"),
        p!("speed", Num, N(0.5), -100.0, 100.0, U::None, "Noise evolution per second"),
    ]),
    // ---- After Effects: generate
    fx!("particles", ["particleworld", "ccparticleworld", "particlesystems", "ccparticlesystems", "particlesystemsii", "particleplayground", "emitter"], Native, "generate", "Particles (CC Particle World / Particle Systems II): an emitter shooting particles with gravity, drag, wind, size, color and opacity over life; exact on every frame", [
        p!("rate", Num, N(40.0), 0.0, 5000.0, U::None, "Birth rate (particles per second; key it to 0 to stop)", ["birthrate"]),
        p!("life", Num, N(1.5), 0.01, 60.0, U::Sec, "Longevity (s)", ["longevity", "lifespan"]),
        p!("pos", Vec2, Center, -INF, INF, U::Px, "Emitter position (comp px; animate it to move the source)", ["producer", "position"]),
        p!("radiusX", Num, N(0.0), 0.0, 1e5, U::Px, "Emitter width px (0 = a point)"),
        p!("radiusY", Num, N(0.0), 0.0, 1e5, U::Px, "Emitter height px"),
        p!("velocity", Num, N(320.0), 0.0, 1e5, U::Px, "Speed (px per second)", ["speed"]),
        p!("velRandom", Num, N(0.5), 0.0, 1.0, U::Frac, "Speed randomness"),
        p!("direction", Num, N(0.0), -INF, INF, U::Deg, "Direction (0 = up, 90 = right, 180 = down)", ["dir"]),
        p!("spread", Num, N(360.0), 0.0, 360.0, U::Deg, "Spread angle (360 = every direction)"),
        p!("gravity", Num, N(250.0), -1e5, 1e5, U::Px, "Gravity px/s² (+ falls down, - floats up)"),
        p!("resistance", Num, N(0.0), 0.0, 10.0, U::None, "Air resistance (drag)", ["drag"]),
        p!("wind", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Wind px/s² (x, y)"),
        ps!("type", Enum(PARTICLE_TYPES), S("faded"), "Particle type", ["particletype", "shape"]),
        p!("size", Num, N(14.0), 0.0, 2000.0, U::Px, "Birth size px", ["birthsize"]),
        p!("endSize", Num, N(4.0), 0.0, 2000.0, U::Px, "Death size px", ["deathsize"]),
        p!("sizeRandom", Num, N(0.4), 0.0, 1.0, U::Frac, "Size randomness"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Birth color", ["birthcolor"]),
        p!("endColor", Color, C("#ff7a18"), -INF, INF, U::None, "Death color", ["deathcolor"]),
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Maximum opacity", ["maxopacity"]),
        p!("fadeIn", Num, N(0.1), 0.0, 1.0, U::Frac, "Fade in (share of life)"),
        p!("fadeOut", Num, N(0.5), 0.0, 1.0, U::Frac, "Fade out (share of life)"),
        p!("spin", Num, N(0.0), -INF, INF, U::Deg, "Spin in degrees per second (stars, squares)", ["rotationspeed"]),
        p!("streak", Num, N(0.04), 0.0, 2.0, U::Sec, "Line particles: streak length (seconds of motion)"),
        ps!("seed", Num, N(1.0), "Random seed", ["randomseed"]),
        ps!("paint", Enum(&["over", "replace", "add"]), S("over"), "Over the layer, replacing it (apply to a solid), or added (glow)"),
    ]),
    fx!("rainfall", ["ccrainfall", "rain"], Native, "generate", "Rainfall: falling rain streaks over the layer", [
        p!("amount", Num, N(400.0), 0.0, 20000.0, U::None, "Drops", ["drops"]),
        p!("speed", Num, N(2400.0), 0.0, 1e5, U::Px, "Speed px/s"),
        p!("angle", Num, N(12.0), -80.0, 80.0, U::Deg, "Wind angle"),
        p!("length", Num, N(50.0), 0.0, 2000.0, U::Px, "Drop length px", ["size"]),
        p!("width", Num, N(1.5), 0.1, 50.0, U::Px, "Drop width px"),
        p!("opacity", Num, N(0.35), 0.0, 1.0, U::Frac, "Opacity"),
        p!("color", Color, C("#dfe8f0"), -INF, INF, U::None, "Color"),
        p!("depth", Num, N(0.6), 0.0, 1.0, U::Frac, "Depth variation (far drops are smaller and slower)"),
        ps!("seed", Num, N(1.0), "Random seed"),
    ]),
    fx!("snowfall", ["ccsnowfall", "snow"], Native, "generate", "Snowfall: drifting snow over the layer", [
        p!("amount", Num, N(300.0), 0.0, 20000.0, U::None, "Flakes", ["flakes"]),
        p!("speed", Num, N(90.0), 0.0, 1e5, U::Px, "Fall speed px/s"),
        p!("size", Num, N(6.0), 0.1, 500.0, U::Px, "Flake size px"),
        p!("wiggle", Num, N(30.0), 0.0, 2000.0, U::Px, "Side-to-side drift px"),
        p!("wind", Num, N(10.0), -1e4, 1e4, U::Px, "Wind px/s", ["drift"]),
        p!("opacity", Num, N(0.9), 0.0, 1.0, U::Frac, "Opacity"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        p!("depth", Num, N(0.7), 0.0, 1.0, U::Frac, "Depth variation"),
        ps!("seed", Num, N(1.0), "Random seed"),
    ]),
    fx!("bubbles", ["foam", "ccfoam", "ccbubbles"], Native, "generate", "Bubbles: rising, wobbling bubbles over the layer", [
        p!("amount", Num, N(60.0), 0.0, 5000.0, U::None, "Bubbles"),
        p!("speed", Num, N(120.0), 0.0, 1e5, U::Px, "Rise speed px/s"),
        p!("size", Num, N(24.0), 1.0, 2000.0, U::Px, "Size px"),
        p!("wobble", Num, N(20.0), 0.0, 2000.0, U::Px, "Wobble px"),
        p!("opacity", Num, N(0.8), 0.0, 1.0, U::Frac, "Opacity"),
        p!("color", Color, C("#cfefff"), -INF, INF, U::None, "Color"),
        ps!("seed", Num, N(1.0), "Random seed"),
    ]),
    fx!("starburst", ["ccstarburst", "starfield", "warpspeed", "hyperspace"], Native, "generate", "Star Burst: a field of stars flying toward the camera (hyperspace, space flights)", [
        p!("amount", Num, N(400.0), 0.0, 20000.0, U::None, "Stars"),
        p!("speed", Num, N(0.6), -10.0, 10.0, U::None, "Speed (depth per second)"),
        p!("size", Num, N(3.0), 0.1, 200.0, U::Px, "Star size px"),
        p!("streak", Num, N(0.5), 0.0, 1.0, U::Frac, "Streaks"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Vanishing point (comp px)"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        ps!("seed", Num, N(1.0), "Random seed"),
    ]),
    fx!("lightning", ["advancedlightning", "bolt", "electricity"], Native, "generate", "Lightning: a branching electric bolt between two points that strikes again and again", [
        p!("from", Vec2, V(960.0, 80.0), -INF, INF, U::Px, "Origin (comp px)", ["origin"]),
        p!("to", Vec2, V(960.0, 1000.0), -INF, INF, U::Px, "Direction / end point (comp px)", ["end"]),
        p!("branches", Num, N(0.35), 0.0, 1.0, U::Frac, "Branching"),
        p!("detail", Num, N(6.0), 1.0, 10.0, U::None, "Detail (subdivisions)"),
        p!("chaos", Num, N(0.25), 0.0, 1.0, U::Frac, "Jaggedness"),
        p!("width", Num, N(3.0), 0.1, 200.0, U::Px, "Core width px"),
        p!("glow", Num, N(18.0), 0.0, 500.0, U::Px, "Glow radius px"),
        p!("color", Color, C("#5aa9ff"), -INF, INF, U::None, "Glow color"),
        p!("core", Color, C("#ffffff"), -INF, INF, U::None, "Core color"),
        p!("rate", Num, N(12.0), 0.01, 120.0, U::Hz, "New strikes per second", ["speed"]),
        p!("flicker", Num, N(0.3), 0.0, 1.0, U::Frac, "Brightness flicker"),
        ps!("seed", Num, N(1.0), "Random seed"),
        ps!("paint", Enum(&["add", "over", "replace"]), S("add"), "Added (glowing), over the layer, or replacing it"),
    ]),
    fx!("beam", ["laser", "laserbeam"], Native, "generate", "Beam: a glowing laser shot from one point to another (animate time 0 -> 1)", [
        p!("from", Vec2, V(200.0, 540.0), -INF, INF, U::Px, "Start (comp px)", ["start"]),
        p!("to", Vec2, V(1720.0, 540.0), -INF, INF, U::Px, "End (comp px)", ["end"]),
        p!("time", Num, N(1.0), 0.0, 1.0, U::Frac, "Where the beam's head is along the path (animate 0 -> 1)"),
        p!("length", Num, N(0.4), 0.0, 1.0, U::Frac, "Share of the path lit"),
        p!("width", Num, N(8.0), 0.1, 1000.0, U::Px, "Start width px", ["startthickness"]),
        p!("endWidth", Num, N(8.0), 0.1, 1000.0, U::Px, "End width px", ["endthickness"]),
        p!("soft", Num, N(0.5), 0.0, 1.0, U::Frac, "Softness"),
        p!("color", Color, C("#ff3b6b"), -INF, INF, U::None, "Outside color"),
        p!("core", Color, C("#ffffff"), -INF, INF, U::None, "Inside color"),
        p!("glow", Num, N(20.0), 0.0, 1000.0, U::Px, "Glow px"),
    ]),
    fx!("lightrays", ["cclightrays", "godrays", "rays", "lightburst", "cclightburst", "volumetric"], Native, "generate", "Light Rays: streaks of light radiating from a point through the layer's bright parts (god rays; threshold=0 is a light burst of the whole layer)", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("intensity", Num, N(1.0), 0.0, 10.0, U::None, "Intensity"),
        p!("length", Num, N(0.35), 0.0, 1.0, U::Frac, "Ray length (share of the way to the center)", ["radius"]),
        p!("threshold", Num, N(0.55), 0.0, 1.0, U::Frac, "Only brighter parts make rays (0 = all of it)"),
        p!("color", Color, C("none"), -INF, INF, U::None, "Tint (none = the layer's colors)"),
    ]),
    fx!("lightsweep", ["cclightsweep", "shine", "glint"], Native, "generate", "Light Sweep: a band of light passing across the layer (logo and text shines; animate center)", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Band center (comp px; animate it across)"),
        p!("angle", Num, N(-30.0), -INF, INF, U::Deg, "Band direction", ["direction"]),
        p!("width", Num, N(60.0), 0.5, 1e5, U::Px, "Band width px", ["sweepwidth"]),
        p!("soft", Num, N(0.7), 0.0, 1.0, U::Frac, "Softness"),
        p!("intensity", Num, N(0.8), 0.0, 5.0, U::None, "Intensity", ["sweepintensity"]),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Light color"),
        ps!("shape", Enum(&["smooth", "linear", "sharp"]), S("smooth"), "Band profile"),
    ]),
    fx!("cellpattern", ["cell", "worley", "voronoi"], Native, "generate", "Cell Pattern: bubbles, crystals, plates or tubes (Worley noise) over the layer; on a solid it makes a background", [
        ps!("type", Enum(&["bubbles", "crystals", "plates", "tubular", "static"]), S("bubbles"), "Cell pattern"),
        p!("size", Num, N(80.0), 2.0, 1e5, U::Px, "Cell size px"),
        p!("evolution", Num, N(0.0), -INF, INF, U::Deg, "Evolution (animate it)", ["phase"]),
        p!("contrast", Num, N(1.0), 0.0, 10.0, U::None, "Contrast"),
        p!("brightness", Num, N(0.0), -1.0, 1.0, U::None, "Brightness"),
        p!("c1", Color, C("#000000"), -INF, INF, U::None, "Dark color"),
        p!("c2", Color, C("#ffffff"), -INF, INF, U::None, "Light color"),
        p!("offset", Vec2, V(0.0, 0.0), -INF, INF, U::Px, "Offset px (animate to drift)"),
        ps!("invert", Bool, B(false), "Invert"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
        ps!("seed", Num, N(1.0), "Random seed"),
    ]),
    fx!("radiowaves", ["radiowave", "pulses", "shockwave"], Native, "generate", "Radio Waves: rings expanding from a point (pings, sonar, pulses)", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)", ["producer"]),
        p!("frequency", Num, N(1.5), 0.01, 120.0, U::Hz, "Waves per second"),
        p!("speed", Num, N(300.0), 0.0, 1e5, U::Px, "Expansion speed px/s", ["expansion"]),
        p!("width", Num, N(6.0), 0.1, 1000.0, U::Px, "Ring width px", ["strokewidth"]),
        p!("life", Num, N(2.0), 0.01, 60.0, U::Sec, "Each ring's life (s)", ["lifespan"]),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Start opacity"),
        ps!("shape", Enum(&["circle", "square", "diamond"]), S("circle"), "Shape"),
        p!("soft", Num, N(0.3), 0.0, 1.0, U::Frac, "Edge softness"),
    ]),
    fx!("circle", ["circlefx", "ringfx"], Native, "generate", "Circle: a filled circle or a ring drawn on the layer", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("radius", Num, N(200.0), 0.0, 1e5, U::Px, "Radius px"),
        p!("thickness", Num, N(0.0), 0.0, 1e5, U::Px, "Ring thickness px (0 = filled)", ["edge"]),
        p!("feather", Num, N(0.0), 0.0, 1e4, U::Px, "Feather px"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        ps!("invert", Bool, B(false), "Everything but the circle"),
    ]),
    fx!("maskstroke", ["strokemask", "writeon", "pathstroke", "strokepath"], Native, "generate", "Stroke along the layer's masks with start and end (After Effects' Stroke; animate end 0 -> 100 to write it on)", [
        ps!("path", Str, S(""), "Mask to stroke (m1); empty = every mask", ["onmask", "usemask"]),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        p!("width", Num, N(6.0), 0.1, 1000.0, U::Px, "Brush size px", ["brushsize"]),
        p!("start", Num, N(0.0), 0.0, 100.0, U::Pct, "Start %"),
        p!("end", Num, N(100.0), 0.0, 100.0, U::Pct, "End % (animate 0 -> 100 to write on)"),
        p!("hardness", Num, N(1.0), 0.0, 1.0, U::Frac, "Brush hardness"),
        ps!("dash", Str, S(""), "Dashes 'on,off' px"),
        ps!("paint", Enum(&["over", "reveal", "alone"]), S("over"), "On the layer, revealing the layer along the stroke, or the stroke alone"),
    ]),
    fx!("vegas", ["ccvegas", "marchingants"], Native, "generate", "Vegas: dashes of light running along the layer's masks (animate rotation)", [
        ps!("path", Str, S(""), "Mask (m1); empty = every mask", ["onmask"]),
        p!("segments", Num, N(8.0), 1.0, 500.0, U::None, "Segments"),
        p!("length", Num, N(0.5), 0.01, 1.0, U::Frac, "Share of each segment lit"),
        p!("rotation", Num, N(0.0), -INF, INF, U::Deg, "Rotation (animate to make them run)"),
        p!("width", Num, N(4.0), 0.1, 1000.0, U::Px, "Width px"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        p!("glow", Num, N(0.0), 0.0, 500.0, U::Px, "Glow px"),
        ps!("paint", Enum(&["over", "alone"]), S("over"), "On the layer, or alone"),
    ]),
    fx!("timecode", ["timecodefx", "burnin"], Native, "generate", "Timecode: timecode or frame numbers burned into the layer (review copies)", [
        ps!("format", Enum(&["timecode", "frames", "seconds", "feet"]), S("timecode"), "Format"),
        p!("pos", Vec2, V(960.0, 1000.0), -INF, INF, U::Px, "Position (comp px)"),
        p!("size", Num, N(48.0), 4.0, 2000.0, U::Px, "Text size px"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Text color"),
        p!("bg", Color, C("#000000aa"), -INF, INF, U::None, "Box color (none = no box)"),
        ps!("offset", Num, N(0.0), "Start offset (s)"),
        ps!("source", Enum(&["comp", "layer"]), S("comp"), "Count from the comp start or the layer start"),
    ]),
    fx!("numbers", ["numbersfx"], Native, "generate", "Numbers: a number drawn on the layer (key value to count), with decimals, separators, prefix and suffix", [
        p!("value", Num, N(0.0), -1e15, 1e15, U::None, "Value (keyframe it to count)"),
        ps!("decimals", Num, N(0.0), "Decimal places"),
        ps!("prefix", Str, S(""), "Prefix ($)"),
        ps!("suffix", Str, S(""), "Suffix (%)"),
        ps!("separators", Bool, B(true), "Thousands separators"),
        p!("pos", Vec2, Center, -INF, INF, U::Px, "Position (comp px)"),
        p!("size", Num, N(96.0), 4.0, 2000.0, U::Px, "Text size px"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        ps!("font", Str, S("Inter"), "Font"),
    ]),
    // ---- After Effects: perspective
    fx!("anaglyph", ["3dglasses", "stereo3d"], Native, "perspective", "3D Glasses: a red/cyan anaglyph of the layer offset left and right", [
        p!("offset", Num, N(8.0), -500.0, 500.0, U::Px, "Separation px"),
        ps!("mode", Enum(&["redcyan", "redblue", "greenmagenta"]), S("redcyan"), "Glasses"),
    ]),
    fx!("radialshadow", [], Native, "perspective", "Radial Shadow: a shadow cast from a point light onto the plane behind (bigger and softer farther from the light)", [
        p!("light", Vec2, V(960.0, 0.0), -INF, INF, U::Px, "Light position (comp px)", ["source"]),
        p!("distance", Num, N(25.0), 0.0, 10000.0, U::None, "Projection distance (shadow size)"),
        p!("opacity", Num, N(0.5), 0.0, 1.0, U::Frac, "Opacity"),
        p!("soft", Num, N(10.0), 0.0, 1000.0, U::Px, "Softness px", ["softness"]),
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Shadow color"),
        ps!("alone", Bool, B(false), "Shadow only"),
    ]),
    fx!("beveledges", [], Native, "perspective", "Bevel Edges: a beveled, lit frame around the layer's edges (buttons, tiles)", [
        p!("thickness", Num, N(0.06), 0.0, 0.5, U::Frac, "Edge thickness (share of the layer)"),
        p!("angle", Num, N(-45.0), -INF, INF, U::Deg, "Light angle", ["lightangle"]),
        p!("intensity", Num, N(0.4), 0.0, 1.0, U::Frac, "Light intensity"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Light color"),
    ]),
    fx!("spotlight", ["ccspotlight"], Native, "perspective", "Spotlight: a pool of light on the layer, darker outside it", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Pool center (comp px)"),
        p!("size", Num, N(300.0), 1.0, 1e5, U::Px, "Pool radius px"),
        p!("feather", Num, N(200.0), 0.0, 1e5, U::Px, "Feather px"),
        p!("intensity", Num, N(0.3), 0.0, 3.0, U::None, "Light added"),
        p!("darkness", Num, N(0.6), 0.0, 1.0, U::Frac, "Darkness outside"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Light color"),
        p!("aspect", Num, N(1.0), 0.05, 20.0, U::None, "Width / height of the pool"),
    ]),
    // ---- After Effects: stylize
    fx!("cartoon", ["toon", "celshade"], Native, "stylize", "Cartoon: flat shading with dark outlines", [
        p!("detail", Num, N(4.0), 0.0, 100.0, U::Px, "Smoothing radius px", ["detailradius"]),
        p!("steps", Num, N(5.0), 2.0, 16.0, U::None, "Shading steps"),
        p!("edge", Num, N(0.25), 0.0, 1.0, U::Frac, "Edge threshold (lower = more lines)", ["threshold"]),
        p!("edgeWidth", Num, N(1.5), 0.5, 20.0, U::Px, "Edge width px"),
        p!("edgeColor", Color, C("#000000"), -INF, INF, U::None, "Edge color"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("brushstrokes", ["painterly", "paintstrokes", "oilpaint"], Native, "stylize", "Brush Strokes: a painted look made of short strokes", [
        p!("length", Num, N(12.0), 1.0, 500.0, U::Px, "Stroke length px"),
        p!("size", Num, N(6.0), 1.0, 500.0, U::Px, "Brush size px", ["brushsize"]),
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Stroke angle"),
        p!("random", Num, N(0.5), 0.0, 1.0, U::Frac, "Angle randomness"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Amount"),
    ]),
    fx!("roughen", ["roughenedges", "torn"], Native, "stylize", "Roughen Edges: eaten, torn, spiky or rusty edges on the layer's alpha (text, logos)", [
        ps!("type", Enum(&["roughen", "cut", "spiky", "rusty", "roughencolor"]), S("roughen"), "Edge type"),
        p!("border", Num, N(8.0), 0.0, 1000.0, U::Px, "Border px"),
        p!("sharpness", Num, N(1.0), 0.05, 10.0, U::None, "Edge sharpness", ["edgesharpness"]),
        p!("scale", Num, N(40.0), 1.0, 1e4, U::Px, "Fractal size px"),
        p!("complexity", Num, N(3.0), 1.0, 10.0, U::None, "Complexity"),
        p!("evolution", Num, N(0.0), -INF, INF, U::Deg, "Evolution (animate for crawling edges)", ["phase"]),
        p!("color", Color, C("#5a2d0c"), -INF, INF, U::None, "Edge color (rusty, roughen color)", ["edgecolor"]),
    ]),
    fx!("scatter", [], Native, "stylize", "Scatter: pixels jumped around randomly (sandy, dissolving looks)", [
        p!("amount", Num, N(10.0), 0.0, 1000.0, U::Px, "Scatter amount px"),
        ps!("grain", Enum(&["both", "h", "v"]), S("both"), "Direction"),
        ps!("animated", Bool, B(true), "New scatter every frame"),
    ]),
    fx!("glass", ["ccglass", "glassbump"], Native, "stylize", "Glass: a bumpy glass surface from the layer's own brightness, with refraction and light", [
        ps!("map", Str, S(""), "Bump layer (id or name; empty = this layer's own brightness)", ["bumpmap"]),
        p!("height", Num, N(1.0), 0.0, 10.0, U::None, "Bump height"),
        p!("soft", Num, N(6.0), 0.0, 200.0, U::Px, "Bump softness px", ["softness"]),
        p!("displace", Num, N(10.0), 0.0, 500.0, U::Px, "Refraction px", ["displacement"]),
        p!("angle", Num, N(-45.0), -INF, INF, U::Deg, "Light angle"),
        p!("light", Num, N(0.6), 0.0, 3.0, U::None, "Light intensity"),
        p!("specular", Num, N(0.4), 0.0, 3.0, U::None, "Highlight"),
    ]),
    fx!("plastic", ["ccplastic"], Native, "stylize", "Plastic: shiny embossed lighting from the layer's own brightness", [
        p!("height", Num, N(1.5), 0.0, 10.0, U::None, "Bump height"),
        p!("soft", Num, N(4.0), 0.0, 200.0, U::Px, "Bump softness px", ["softness"]),
        p!("displace", Num, N(0.0), 0.0, 500.0, U::Px, "Refraction px"),
        p!("angle", Num, N(-45.0), -INF, INF, U::Deg, "Light angle"),
        p!("light", Num, N(0.8), 0.0, 3.0, U::None, "Light intensity"),
        p!("specular", Num, N(1.0), 0.0, 3.0, U::None, "Highlight"),
    ]),
    fx!("hextile", ["cchextile", "hexagons", "hexmosaic"], Native, "stylize", "Hex Tile: a hexagonal mosaic", [
        p!("size", Num, N(24.0), 2.0, 2000.0, U::Px, "Hex size px"),
        p!("rotation", Num, N(0.0), -INF, INF, U::Deg, "Rotation"),
        p!("border", Num, N(0.0), 0.0, 200.0, U::Px, "Gap px"),
        p!("borderColor", Color, C("#000000"), -INF, INF, U::None, "Gap color"),
    ]),
    fx!("thresholdrgb", ["ccthresholdrgb"], Native, "stylize", "Threshold RGB: a separate threshold per channel", [
        p!("red", Num, N(0.5), 0.0, 1.0, U::Frac, "Red threshold"),
        p!("green", Num, N(0.5), 0.0, 1.0, U::Frac, "Green threshold"),
        p!("blue", Num, N(0.5), 0.0, 1.0, U::Frac, "Blue threshold"),
    ]),
    fx!("innerglow", ["innerglowstyle"], Native, "stylize", "Inner Glow (layer style): a glow along the inside of the layer's edges", [
        p!("color", Color, C("#ffd27a"), -INF, INF, U::None, "Glow color"),
        p!("size", Num, N(16.0), 0.0, 1000.0, U::Px, "Size px"),
        p!("opacity", Num, N(0.75), 0.0, 1.0, U::Frac, "Opacity"),
        ps!("source", Enum(&["edge", "center"]), S("edge"), "Glow from the edges or the center"),
    ]),
    fx!("satin", ["satinstyle"], Native, "stylize", "Satin (layer style): silky inner shading from offset copies of the layer's shape", [
        p!("color", Color, C("#000000"), -INF, INF, U::None, "Color"),
        p!("opacity", Num, N(0.5), 0.0, 1.0, U::Frac, "Opacity"),
        p!("angle", Num, N(19.0), -INF, INF, U::Deg, "Angle"),
        p!("distance", Num, N(11.0), 0.0, 1000.0, U::Px, "Distance px"),
        p!("size", Num, N(14.0), 0.0, 1000.0, U::Px, "Size px"),
        ps!("invert", Bool, B(false), "Invert"),
    ]),
    fx!("growbounds", ["grow"], Native, "utility", "Grow Bounds: gives the effects after it room to draw outside the layer", [ps!("pixels", Num, N(100.0), "Pixels added on every side")]),
    // ---- After Effects: transitions (animate completion 0 -> 100)
    fx!("cardwipe", ["cardflip"], Native, "transition", "Card Wipe: the layer flips away card by card", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        ps!("rows", Num, N(6.0), "Rows"),
        ps!("cols", Num, N(10.0), "Columns", ["columns"]),
        ps!("axis", Enum(&["y", "x"]), S("y"), "Flip axis"),
        ps!("order", Enum(&["left", "right", "up", "down", "random"]), S("left"), "Where the flipping starts"),
        p!("spread", Num, N(0.6), 0.0, 0.95, U::Frac, "Stagger between cards"),
    ]),
    fx!("gridwipe", ["ccgridwipe"], Native, "transition", "Grid Wipe: squares shrink away across the layer", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("size", Num, N(60.0), 2.0, 2000.0, U::Px, "Square size px"),
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Sweep direction"),
    ]),
    fx!("jaws", ["ccjaws"], Native, "transition", "Jaws: a jagged, toothed edge wipe", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Direction"),
        p!("teeth", Num, N(60.0), 2.0, 2000.0, U::Px, "Tooth width px", ["width"]),
        p!("height", Num, N(40.0), 0.0, 2000.0, U::Px, "Tooth height px"),
    ]),
    fx!("lightwipe", ["cclightwipe"], Native, "transition", "Light Wipe: an iris that closes on a glowing edge", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("intensity", Num, N(1.0), 0.0, 10.0, U::None, "Edge glow"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Glow color"),
        ps!("shape", Enum(&["round", "square", "doors"]), S("round"), "Shape"),
    ]),
    fx!("linesweep", ["cclinesweep", "stripeswipe"], Native, "transition", "Line Sweep: staggered stripes wipe the layer away", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Direction"),
        p!("thickness", Num, N(30.0), 1.0, 2000.0, U::Px, "Stripe thickness px"),
        p!("slant", Num, N(0.5), 0.0, 1.0, U::Frac, "Stagger"),
    ]),
    fx!("blockload", ["ccblockload"], Native, "transition", "Block Load: the layer appears in ever finer blocks (animate completion 0 -> 100)", [
        p!("completion", Num, N(100.0), 0.0, 100.0, U::Pct, "Completion %"),
        p!("blocks", Num, N(8.0), 1.0, 12.0, U::None, "Coarsest block steps"),
    ]),
    // ---- After Effects: time
    fx!("forcemblur", ["ccforcemotionblur", "forcemotionblur", "pixelmotionblur"], Native, "time", "Force Motion Blur: averages the layer over the shutter (motion blur for movement inside precomps and footage)", [
        ps!("samples", Num, N(8.0), "Samples (2-32)"),
        ps!("shutter", Num, N(180.0), "Shutter angle"),
    ]),
    fx!("widetime", ["ccwidetime"], Native, "time", "Wide Time: blends the frames before and after (dreamy smears)", [
        ps!("forward", Num, N(3.0), "Frames after"),
        ps!("backward", Num, N(3.0), "Frames before"),
    ]),
    fx!("timedifference", ["timediff", "framedifference"], Native, "time", "Time Difference: the difference between the layer now and at another time (motion outlines)", [
        ps!("offset", Num, N(-0.0333), "Time offset (s)"),
        ps!("contrast", Num, N(1.0), "Contrast"),
        ps!("absolute", Bool, B(true), "Absolute difference (off: signed around mid-gray)"),
    ]),
    // ---- After Effects: expression controls (values for expressions; they draw nothing)
    fx!("slider", ["slidercontrol"], Native, "control", "Slider Control: a number for expressions (effect('Slider'))", [p!("value", Num, N(0.0), -1e9, 1e9, U::None, "Slider value", ["slider"])]),
    fx!("anglecontrol", ["angle"], Native, "control", "Angle Control: an angle for expressions", [p!("value", Num, N(0.0), -INF, INF, U::Deg, "Angle", ["angle"])]),
    fx!("checkbox", ["checkboxcontrol"], Native, "control", "Checkbox Control: on/off for expressions (1 or 0)", [p!("value", Bool, B(false), -INF, INF, U::None, "Checkbox", ["checkbox"])]),
    fx!("colorcontrol", ["colorctl"], Native, "control", "Color Control: a color for expressions", [p!("value", Color, C("#ffffff"), -INF, INF, U::None, "Color", ["color"])]),
    fx!("point", ["pointcontrol"], Native, "control", "Point Control: a point for expressions", [p!("value", Vec2, Center, -INF, INF, U::Px, "Point", ["point"])]),
    fx!("dropdown", ["dropdowncontrol", "menucontrol"], Native, "control", "Dropdown Menu Control: a choice (1, 2, 3 ...) for expressions", [p!("value", Num, N(1.0), 1.0, 100.0, U::None, "Menu item number", ["menu"]), ps!("options", Str, S("One,Two,Three"), "Item names")]),
    fx!("layercontrol", [], Native, "control", "Layer Control: a layer for expressions", [ps!("layer", Str, S(""), "Layer id or name")]),
    // ---- After Effects 1.6: the rest of the effects menu
    // blur & sharpen
    fx!("radialfastblur", ["ccradialfastblur", "fastradialblur"], Native, "blur", "Radial Fast Blur: streaks from a center (bright streaks for light bursts, dark for shadows)", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("amount", Num, N(50.0), 0.0, 100.0, U::Pct, "Streak length %"),
        ps!("zoom", Enum(&["standard", "brightest", "darkest"]), S("standard"), "Standard averages; brightest keeps the light streaks; darkest the dark ones"),
    ]),
    fx!("reduceflicker", ["reduceinterlaceflicker", "interlaceflicker"], Native, "blur", "Reduce Interlace Flicker: a soft vertical blur that calms thin horizontal lines", [
        p!("softness", Num, N(1.0), 0.0, 20.0, U::Px, "Softness px"),
    ]),
    fx!("deblur", ["camerashakedeblur", "shakedeblur", "motiondeblur"], Native, "blur", "Camera-Shake Deblur (directional): sharpens along the direction a shaky camera smeared the frame", [
        p!("amount", Num, N(1.0), 0.0, 5.0, U::None, "Sharpening amount"),
        p!("radius", Num, N(4.0), 0.5, 50.0, U::Px, "Blur length px it undoes"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Blur direction"),
    ]),
    // channel
    fx!("blend", ["blendfx", "blendlayers"], Native, "channel", "Blend: mixes another layer into this one (crossfade, color only, tint only, darken, lighten)", [
        ps!("with", Str, S(""), "The other layer (id or name)", ["source"]),
        ps!("mode", Enum(&["crossfade", "coloronly", "tintonly", "darken", "lighten"]), S("crossfade"), "How it mixes"),
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Blend with original (0 = original)", ["blendwithoriginal"]),
    ]),
    fx!("calculations", ["calc", "calculationsfx"], Native, "channel", "Calculations: combines a channel of this layer with a channel of another layer by a blend mode", [
        ps!("with", Str, S(""), "Second layer (id or name; empty = itself)", ["second"]),
        ps!("input", Enum(&["rgba", "gray", "red", "green", "blue", "alpha"]), S("rgba"), "Input channel"),
        ps!("second", Enum(&["rgba", "gray", "red", "green", "blue", "alpha"]), S("rgba"), "Second layer channel", ["secondchannel"]),
        ps!("mode", Enum(BLEND_MODES), S("multiply"), "Blending mode"),
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Second layer opacity"),
        ps!("invert", Bool, B(false), "Invert the input"),
        ps!("invertSecond", Bool, B(false), "Invert the second layer"),
        ps!("preserve", Bool, B(true), "Preserve transparency"),
    ]),
    fx!("channelcombiner", ["channelcombine", "combiner"], Native, "channel", "Channel Combiner: converts between RGB, HLS and YUV, or puts one channel into all", [
        ps!("from", Enum(&["rgbtohls", "hlstorgb", "rgbtoyuv", "yuvtorgb", "lightness", "hue", "saturation", "red", "green", "blue", "alpha", "max", "min"]), S("lightness"), "Conversion / source"),
        ps!("to", Enum(&["all", "red", "green", "blue", "alpha"]), S("all"), "Target channel for a single source"),
        ps!("invert", Bool, B(false), "Invert"),
    ]),
    fx!("compoundarithmetic", ["comparith", "compoundmath"], Native, "channel", "Compound Arithmetic: combines this layer with another layer pixel by pixel (add, difference, and, xor ...)", [
        ps!("with", Str, S(""), "Second layer (id or name)", ["second"]),
        ps!("op", Enum(&["copy", "add", "subtract", "multiply", "difference", "and", "or", "xor", "lighten", "darken", "min", "max", "screen", "overlay", "hardlight"]), S("add"), "Operator", ["operator"]),
        ps!("channels", Enum(&["rgb", "argb", "alpha"]), S("rgb"), "Channels it works on"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend with original"),
    ]),
    fx!("setmatte", ["setmattefx", "mattefrom"], Native, "channel", "Set Matte: takes this layer's transparency from a channel of another layer (or itself)", [
        ps!("from", Str, S(""), "Layer to take the matte from (empty = this layer)", ["source"]),
        ps!("channel", Enum(&["alpha", "luma", "red", "green", "blue", "hue", "lightness", "saturation", "full", "off"]), S("luma"), "Use for matte"),
        ps!("invert", Bool, B(false), "Invert matte"),
        ps!("premultiply", Bool, B(true), "Premultiply the matte layer"),
    ]),
    fx!("cccomposite", ["composite", "originalover"], Native, "channel", "CC Composite: puts the layer as it was before its effects back over the result (by a blend mode)", [
        p!("opacity", Num, N(1.0), 0.0, 1.0, U::Frac, "Opacity of the original"),
        ps!("mode", Enum(BLEND_MODES), S("normal"), "Composite original mode"),
        ps!("rgbOnly", Bool, B(false), "RGB only (keep the result's transparency)"),
    ]),
    // color correction / utility
    fx!("neutralizer", ["colorneutralizer", "ccneutralizer", "cccolorneutralizer"], Native, "color", "Color Neutralizer: removes color casts separately in the shadows, midtones and highlights", [
        p!("shadows", Color, C("#000000"), -INF, INF, U::None, "Shadow color to neutralize", ["shadowsunbalance"]),
        p!("midtones", Color, C("#808080"), -INF, INF, U::None, "Midtone color to neutralize", ["midtonesunbalance"]),
        p!("highlights", Color, C("#ffffff"), -INF, INF, U::None, "Highlight color to neutralize", ["highlightsunbalance"]),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Strength"),
    ]),
    fx!("coloroffset", ["cccoloroffset", "channelcycle"], Native, "color", "Color Offset: cycles each channel by a phase (psychedelic color cycling; animate the phases)", [
        p!("red", Num, N(0.0), -INF, INF, U::Deg, "Red phase", ["redphase"]),
        p!("green", Num, N(0.0), -INF, INF, U::Deg, "Green phase", ["greenphase"]),
        p!("blue", Num, N(0.0), -INF, INF, U::Deg, "Blue phase", ["bluephase"]),
    ]),
    fx!("kernel", ["cckernel", "convolve", "convolution", "convolutionkernel"], Native, "color", "Kernel: a 3x3 convolution (sharpen, emboss, edge and custom filters)", [
        ps!("matrix", Str, S("0 -1 0 -1 5 -1 0 -1 0"), "Nine numbers row by row", ["kernel"]),
        p!("scale", Num, N(1.0), -100.0, 100.0, U::None, "Divide the sum by"),
        p!("offset", Num, N(0.0), -1.0, 1.0, U::None, "Add to the result (0..1)"),
        ps!("gray", Bool, B(false), "Grayscale result"),
    ]),
    fx!("hlsbalance", ["colorbalancehls", "colourbalancehls"], Native, "color", "Color Balance (HLS): hue, lightness and saturation offsets", [
        p!("hue", Num, N(0.0), -INF, INF, U::Deg, "Hue shift"),
        p!("lightness", Num, N(0.0), -100.0, 100.0, U::None, "Lightness"),
        p!("saturation", Num, N(0.0), -100.0, 100.0, U::None, "Saturation"),
    ]),
    fx!("colorlink", ["colourlink", "matchcolor"], Native, "color", "Color Link: tints the layer with the average (or brightest, darkest...) color of another layer, so it sits in that shot", [
        ps!("from", Str, S(""), "Source layer (id or name)", ["source"]),
        ps!("sample", Enum(&["average", "median", "brightest", "darkest", "maxrgb", "minrgb"]), S("average"), "Sample"),
        ps!("mode", Enum(BLEND_MODES), S("color"), "How the color is applied"),
        p!("amount", Num, N(0.5), 0.0, 1.0, U::Frac, "Opacity of the color"),
    ]),
    fx!("colorstabilizer", ["colorstab", "brightnessstabilizer"], Native, "color", "Color Stabilizer: holds the brightness of a sample area at a set level (calms flicker and exposure drift)", [
        p!("point", Vec2, Center, -INF, INF, U::Px, "Sample point (comp px)", ["sample"]),
        p!("size", Num, N(40.0), 2.0, 4000.0, U::Px, "Sample size px"),
        p!("level", Num, N(0.5), 0.0, 1.0, U::Frac, "Brightness to hold the sample at (from a good frame)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Strength"),
    ]),
    fx!("overbrights", ["ccoverbrights", "clipping", "showclipping"], Native, "utility", "Overbrights: shows clipped highlights (red) and crushed shadows (blue)", [
        p!("threshold", Num, N(0.98), 0.5, 1.0, U::Frac, "Highlight level"),
        p!("shadow", Num, N(0.02), 0.0, 0.5, U::Frac, "Shadow level"),
    ]),
    fx!("compander", ["compand", "compressexpand"], Native, "utility", "Compander: compresses the highlights and expands the shadows (or back) with a smooth curve", [
        p!("compress", Num, N(1.0), 0.1, 10.0, U::None, "Highlight compression"),
        p!("expand", Num, N(1.0), 0.1, 10.0, U::None, "Shadow expansion"),
    ]),
    // distort
    fx!("bezierwarp", ["bezier", "bezierwarpfx"], Native, "distort", "Bezier Warp: bends the layer's edges along four curves (12 points, fractions of the layer: corner, tangent, tangent ... clockwise from top left)", [
        ps!("points", Str, S("0,0 0.33,0 0.67,0 1,0 1,0.33 1,0.67 1,1 0.67,1 0.33,1 0,1 0,0.67 0,0.33"), "12 points x,y clockwise from the top-left vertex (vertex, tangent, tangent, vertex ...)", ["pts"]),
        p!("bend", Vec2, V(0.0, 0.0), -INF, INF, U::Frac, "Adds a bow to the top/bottom (x) and sides (y) without editing points (animatable)"),
    ]),
    fx!("meshwarp", ["mesh", "gridwarp"], Native, "distort", "Mesh Warp: a grid over the layer whose points you move (smooth bending of faces and objects)", [
        ps!("rows", Num, N(4.0), "Rows (1-20)"),
        ps!("cols", Num, N(4.0), "Columns (1-20)", ["columns"]),
        ps!("moves", Str, S(""), "Point moves 'col,row:dx,dy ...' in comp px (0,0 is the top-left point)", ["offsets"]),
        p!("amount", Num, N(1.0), -5.0, 5.0, U::None, "Scale of every move (animate 0 -> 1)"),
    ]),
    fx!("bendit", ["ccbendit", "bend"], Native, "distort", "Bend It: bends the layer between two points like a flexible strip", [
        p!("bend", Num, N(30.0), -INF, INF, U::Deg, "Bend amount"),
        p!("start", Vec2, V(0.5, 0.0), -INF, INF, U::Frac, "Start (fraction of the layer)"),
        p!("end", Vec2, V(0.5, 1.0), -INF, INF, U::Frac, "End (fraction of the layer)"),
    ]),
    fx!("bender", ["ccbender"], Native, "distort", "Bender: bends the layer from a base toward its top, with styles", [
        p!("amount", Num, N(30.0), -100.0, 100.0, U::None, "Amount"),
        p!("top", Vec2, V(0.5, 0.0), -INF, INF, U::Frac, "Top (fraction of the layer)"),
        p!("base", Vec2, V(0.5, 1.0), -INF, INF, U::Frac, "Base (fraction of the layer)"),
        ps!("style", Enum(&["bend", "marilyn", "sharp", "boxer"]), S("bend"), "Style"),
    ]),
    fx!("blobbylize", ["ccblobbylize", "blobs", "liquidmetal"], Native, "distort", "Blobbylize: turns the layer into lit liquid blobs (chrome, slime, molten metal)", [
        p!("softness", Num, N(12.0), 0.5, 200.0, U::Px, "Blob softness px"),
        p!("cutAway", Num, N(0.3), 0.0, 1.0, U::Frac, "Cut away (thinner blobs)", ["cutaway"]),
        p!("light", Num, N(1.0), 0.0, 3.0, U::None, "Light intensity"),
        p!("angle", Num, N(-45.0), -INF, INF, U::Deg, "Light direction"),
        p!("refraction", Num, N(8.0), 0.0, 200.0, U::Px, "Refraction px"),
    ]),
    fx!("griddler", ["ccgriddler"], Native, "distort", "Griddler: cuts the layer into tiles that each scale and turn", [
        p!("scaleX", Num, N(100.0), 0.0, 400.0, U::Pct, "Horizontal scale %", ["horizontalscale"]),
        p!("scaleY", Num, N(100.0), 0.0, 400.0, U::Pct, "Vertical scale %", ["verticalscale"]),
        p!("size", Num, N(60.0), 2.0, 2000.0, U::Px, "Tile size px", ["tilesize"]),
        p!("rotation", Num, N(0.0), -INF, INF, U::Deg, "Tile rotation"),
        ps!("cut", Bool, B(true), "Cut tiles (gaps between them)"),
    ]),
    fx!("ripplepulse", ["ccripplepulse", "pulsering"], Native, "distort", "Ripple Pulse: one ripple ring travels out from a center (keyframe level for each pulse)", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("level", Num, N(0.0), 0.0, 100.0, U::Pct, "Pulse position % (animate 0 -> 100)", ["pulselevel"]),
        p!("amplitude", Num, N(20.0), -500.0, 500.0, U::Px, "Amplitude px"),
        p!("width", Num, N(60.0), 1.0, 2000.0, U::Px, "Ring width px"),
        p!("reach", Num, N(1200.0), 10.0, 1e5, U::Px, "Distance the ring travels px"),
    ]),
    fx!("slant", ["ccslant", "italicize"], Native, "distort", "Slant: slants the layer from a floor line (italic, motion, lean)", [
        p!("slant", Num, N(15.0), -80.0, 80.0, U::Deg, "Slant"),
        p!("floor", Num, N(1.0), -INF, INF, U::Frac, "Floor (fraction of the layer height that stays put)"),
        ps!("stretch", Bool, B(false), "Stretch to keep the height"),
    ]),
    fx!("smear", ["ccsmear", "smearfx", "pull"], Native, "distort", "Smear: pulls the image from one point toward another (stretchy, gooey moves)", [
        p!("from", Vec2, V(860.0, 540.0), -INF, INF, U::Px, "From (comp px)"),
        p!("to", Vec2, V(1060.0, 540.0), -INF, INF, U::Px, "To (comp px)"),
        p!("reach", Num, N(100.0), 0.0, 100.0, U::Pct, "Reach %"),
        p!("radius", Num, N(150.0), 1.0, 1e5, U::Px, "Radius px"),
    ]),
    fx!("liquify", ["liquifyfx", "pushwarp", "forwardwarp"], Native, "distort", "Liquify: brush-like distortions as a list of strokes: push, twirl, pucker, bloat, turbulence, shift, reflect (animate amount)", [
        ps!("strokes", Str, S(""), "Strokes ';'-separated: 'push x,y dx,dy r' | 'twirl x,y deg r' | 'pucker x,y amount r' | 'bloat x,y amount r' | 'turbulence x,y amount r' | 'shift x,y dx,dy r' | 'reflect x,y deg r' (comp px)", ["ops", "brush"]),
        p!("amount", Num, N(100.0), -500.0, 500.0, U::Pct, "Distortion percentage (animate it)", ["distortion", "percentage"]),
        p!("evolution", Num, N(0.0), -INF, INF, U::None, "Turbulence evolution (animate for motion)"),
    ]),
    fx!("rollingshutter", ["rollingshutterrepair", "rsrepair", "jello"], Native, "distort", "Rolling Shutter Repair (manual): unskews a fast pan or tilt by the camera's speed and the sensor's scan time", [
        p!("speedX", Num, N(0.0), -1e5, 1e5, U::Px, "Pan speed px per second (keyframe it with the move)"),
        p!("speedY", Num, N(0.0), -1e5, 1e5, U::Px, "Tilt speed px per second"),
        p!("scan", Num, N(0.025), 0.0, 0.1, U::Sec, "Sensor scan time s (top to bottom)", ["rate"]),
    ]),
    fx!("upscale", ["detailupscale", "detailpreservingupscale", "superres"], Native, "distort", "Detail-preserving Upscale: zooms the layer about its center with sharp, clean resampling", [
        p!("scale", Num, N(150.0), 100.0, 1000.0, U::Pct, "Scale %"),
        p!("detail", Num, N(0.5), 0.0, 3.0, U::None, "Detail (sharpening)"),
        p!("noise", Num, N(0.2), 0.0, 1.0, U::Frac, "Reduce noise"),
    ]),
    fx!("basic3d", ["basic3dfx", "swivel"], Native, "perspective", "Basic 3D: swivels and tilts the layer in perspective, with a specular glint", [
        p!("swivel", Num, N(0.0), -INF, INF, U::Deg, "Swivel (around the vertical)"),
        p!("tilt", Num, N(0.0), -INF, INF, U::Deg, "Tilt (around the horizontal)"),
        p!("distance", Num, N(0.0), -1000.0, 1e4, U::Px, "Distance to image px"),
        ps!("glint", Bool, B(false), "Specular highlight", ["specular"]),
    ]),
    fx!("environment", ["ccenvironment", "envmap", "reflection"], Native, "perspective", "Environment: reflects another layer on this one as a chrome environment map, by its own bumps", [
        ps!("map", Str, S(""), "Environment layer (id or name; empty = a studio gradient)", ["environment"]),
        p!("amount", Num, N(0.7), 0.0, 1.0, U::Frac, "Reflection amount"),
        p!("bump", Num, N(10.0), 0.0, 200.0, U::Px, "Bump softness px"),
    ]),
    // expression controls
    fx!("point3d", ["3dpointcontrol", "pointcontrol3d", "3dpoint"], Native, "control", "3D Point Control: an x,y point and a z for expressions", [
        p!("value", Vec2, Center, -INF, INF, U::Px, "Point", ["point"]),
        p!("z", Num, N(0.0), -INF, INF, U::Px, "Z"),
    ]),
    // generate
    fx!("audiospectrum", ["spectrum", "spectrumfx", "visualizer", "equalizer", "audiobars"], Native, "generate", "Audio Spectrum: bars, lines or dots that dance with a layer's sound (along a line or a circle)", [
        ps!("audio", Str, S(""), "Audio layer or media (id or name); its sound is measured the first time", ["audiolayer", "sound"]),
        ps!("shape", Enum(&["line", "circle"]), S("line"), "Along a line (start -> end) or around a circle"),
        p!("start", Vec2, V(360.0, 760.0), -INF, INF, U::Px, "Start point (comp px)", ["startpoint"]),
        p!("end", Vec2, V(1560.0, 760.0), -INF, INF, U::Px, "End point (comp px)", ["endpoint"]),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Circle center (comp px)"),
        p!("radius", Num, N(260.0), 1.0, 1e5, U::Px, "Circle radius px"),
        ps!("bands", Num, N(48.0), "Frequency bands (4-256)"),
        p!("startFreq", Num, N(30.0), 20.0, 20000.0, U::Hz, "Start frequency"),
        p!("endFreq", Num, N(8000.0), 20.0, 20000.0, U::Hz, "End frequency"),
        p!("height", Num, N(300.0), 0.0, 1e4, U::Px, "Maximum height px", ["maxheight"]),
        p!("avg", Num, N(0.09), 0.0, 2.0, U::Sec, "Audio duration averaged s (smoother bars)", ["duration"]),
        p!("thickness", Num, N(10.0), 0.5, 500.0, U::Px, "Bar thickness px"),
        p!("soft", Num, N(0.0), 0.0, 1.0, U::Frac, "Softness", ["softness"]),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Inside color", ["insidecolor"]),
        p!("color2", Color, C("#3fd0ff"), -INF, INF, U::None, "Outside color (tips)", ["outsidecolor"]),
        ps!("display", Enum(&["bars", "lines", "dots"]), S("bars"), "Display: digital bars, analog lines or dots"),
        ps!("side", Enum(&["a", "b", "ab"]), S("a"), "Side the bars grow to (ab = both, mirrored)"),
        ps!("paint", Enum(&["over", "replace"]), S("replace"), "Over the layer, or replace it"),
    ]),
    fx!("audiowaveform", ["waveform", "oscilloscope", "audiowave", "waveformfx"], Native, "generate", "Audio Waveform: a layer's sound drawn as a moving waveform (oscilloscope lines, podcast waves)", [
        ps!("audio", Str, S(""), "Audio layer or media (id or name)", ["audiolayer", "sound"]),
        ps!("shape", Enum(&["line", "circle"]), S("line"), "Along a line or around a circle"),
        p!("start", Vec2, V(360.0, 540.0), -INF, INF, U::Px, "Start point (comp px)"),
        p!("end", Vec2, V(1560.0, 540.0), -INF, INF, U::Px, "End point (comp px)"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Circle center (comp px)"),
        p!("radius", Num, N(260.0), 1.0, 1e5, U::Px, "Circle radius px"),
        ps!("samples", Num, N(200.0), "Displayed samples (8-2000)"),
        p!("span", Num, N(0.4), 0.01, 10.0, U::Sec, "Audio shown s", ["duration"]),
        p!("height", Num, N(200.0), 0.0, 1e4, U::Px, "Maximum height px"),
        p!("thickness", Num, N(4.0), 0.5, 200.0, U::Px, "Thickness px"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        ps!("display", Enum(&["lines", "bars", "dots"]), S("lines"), "Display"),
        ps!("paint", Enum(&["over", "replace"]), S("replace"), "Over the layer, or replace it"),
    ]),
    fx!("gluegun", ["ccgluegun", "gelstroke"], Native, "generate", "Glue Gun: a glossy gel stroke drawn from start to end (animate length)", [
        p!("start", Vec2, V(400.0, 540.0), -INF, INF, U::Px, "Start (comp px)"),
        p!("end", Vec2, V(1520.0, 540.0), -INF, INF, U::Px, "End (comp px)"),
        p!("length", Num, N(100.0), 0.0, 100.0, U::Pct, "Stroke length %"),
        p!("size", Num, N(40.0), 1.0, 2000.0, U::Px, "Brush size px"),
        p!("wiggle", Num, N(20.0), 0.0, 1000.0, U::Px, "Wiggle px"),
        p!("color", Color, C("#7fd4ff"), -INF, INF, U::None, "Color"),
        p!("reflection", Num, N(0.8), 0.0, 2.0, U::None, "Reflection"),
    ]),
    fx!("threads", ["ccthreads", "weave", "fabric"], Native, "generate", "Threads: a woven fabric of threads colored by the layer", [
        p!("width", Num, N(24.0), 2.0, 1000.0, U::Px, "Thread spacing px"),
        p!("overlaps", Num, N(2.0), 1.0, 8.0, U::None, "Overlaps"),
        p!("angle", Num, N(0.0), -INF, INF, U::Deg, "Direction"),
        p!("coverage", Num, N(0.9), 0.1, 1.0, U::Frac, "Coverage"),
        p!("shadow", Num, N(0.5), 0.0, 1.0, U::Frac, "Shadowing"),
    ]),
    fx!("ellipse", ["ellipsefx", "ovalfx"], Native, "generate", "Ellipse: an ellipse ring with soft inside and outside edges", [
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("width", Num, N(600.0), 0.0, 1e5, U::Px, "Width px"),
        p!("height", Num, N(400.0), 0.0, 1e5, U::Px, "Height px"),
        p!("thickness", Num, N(20.0), 0.0, 1e5, U::Px, "Thickness px (0 = filled)"),
        p!("softIn", Num, N(2.0), 0.0, 1000.0, U::Px, "Inside softness px", ["softnessinside"]),
        p!("softOut", Num, N(2.0), 0.0, 1000.0, U::Px, "Outside softness px", ["softnessoutside"]),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Inside color", ["insidecolor"]),
        p!("color2", Color, C("#ffffff"), -INF, INF, U::None, "Outside color", ["outsidecolor"]),
        ps!("paint", Enum(&["over", "replace"]), S("over"), "Over the layer, or replace it"),
    ]),
    fx!("eyedropperfill", ["eyedropper", "samplefill", "pickfill"], Native, "generate", "Eyedropper Fill: fills the layer with a color sampled from it (average, brightest ...)", [
        p!("point", Vec2, Center, -INF, INF, U::Px, "Sample point (comp px)"),
        p!("radius", Num, N(20.0), 0.0, 4000.0, U::Px, "Sample radius px"),
        ps!("sample", Enum(&["average", "brightest", "darkest", "point"]), S("average"), "Sample"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend with original"),
    ]),
    fx!("mandelbrot", ["fractalset", "julia", "juliaset", "fractalfx"], Native, "generate", "Fractal: Mandelbrot and Julia sets (infinite zooms, psychedelic backgrounds)", [
        ps!("set", Enum(&["mandelbrot", "julia", "burningship"]), S("mandelbrot"), "Set"),
        p!("center", Vec2, V(-0.745, 0.11), -INF, INF, U::None, "Center in the plane"),
        p!("zoom", Num, N(1.0), 0.01, 1e12, U::None, "Magnification (animate exponentially for a dive)", ["magnification"]),
        p!("c", Vec2, V(-0.8, 0.156), -INF, INF, U::None, "Julia constant"),
        ps!("iterations", Num, N(160.0), "Iterations (16-2000)"),
        p!("cycle", Num, N(1.0), 0.01, 100.0, U::None, "Color cycles"),
        p!("offset", Num, N(0.0), -INF, INF, U::None, "Color offset (animate to cycle colors)"),
        p!("color", Color, C("#0a0f2c"), -INF, INF, U::None, "Palette start"),
        p!("color2", Color, C("#ffb000"), -INF, INF, U::None, "Palette end"),
        ps!("paint", Enum(&["over", "replace"]), S("replace"), "Over the layer, or replace it"),
    ]),
    fx!("paintbucket", ["bucket", "floodfill", "fillbucket"], Native, "generate", "Paint Bucket: floods a color into the area around a point (coloring line art, filling shapes)", [
        p!("point", Vec2, Center, -INF, INF, U::Px, "Fill point (comp px)"),
        p!("tolerance", Num, N(10.0), 0.0, 100.0, U::Pct, "Tolerance %"),
        p!("color", Color, C("#ff3b30"), -INF, INF, U::None, "Color"),
        p!("feather", Num, N(1.0), 0.0, 100.0, U::Px, "Feather px"),
        ps!("by", Enum(&["rgb", "luma", "alpha"]), S("rgb"), "Compare by"),
        ps!("paint", Enum(&["over", "replace", "fillonly"]), S("over"), "Over the layer, replace it, or the fill alone"),
    ]),
    fx!("scribble", ["scribblefx", "scribblefill", "doodle"], Native, "generate", "Scribble: fills the layer's shape with hand-drawn zigzag strokes that jitter (doodle titles, marker fills)", [
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Stroke angle"),
        p!("width", Num, N(6.0), 0.5, 200.0, U::Px, "Stroke width px"),
        p!("spacing", Num, N(12.0), 1.0, 500.0, U::Px, "Spacing px"),
        p!("wiggle", Num, N(3.0), 0.0, 100.0, U::Px, "Wiggle px"),
        p!("speed", Num, N(4.0), 0.0, 60.0, U::Hz, "Wiggles per second (0 = still)", ["wigglespeed"]),
        p!("start", Num, N(0.0), 0.0, 100.0, U::Pct, "Start %"),
        p!("end", Num, N(100.0), 0.0, 100.0, U::Pct, "End % (animate for a draw-on)"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        ps!("paint", Enum(&["replace", "over", "reveal"]), S("replace"), "Strokes alone, over the layer, or revealing the layer"),
    ]),
    fx!("brushwriteon", ["write-on", "paintwriteon", "brushstroke"], Native, "generate", "Write-on: paints a stroke along the path the (keyframed) brush position takes over time", [
        p!("brush", Vec2, Center, -INF, INF, U::Px, "Brush position (keyframe it along the path)", ["brushposition"]),
        p!("size", Num, N(16.0), 0.5, 2000.0, U::Px, "Brush size px"),
        p!("hardness", Num, N(0.8), 0.0, 1.0, U::Frac, "Brush hardness"),
        p!("color", Color, C("#ffffff"), -INF, INF, U::None, "Color"),
        p!("life", Num, N(0.0), 0.0, 600.0, U::Sec, "Stroke time span s (0 = keeps everything)", ["strokelength", "timespan"]),
        ps!("paint", Enum(&["over", "replace", "reveal"]), S("replace"), "Paint style: on the layer, alone, or revealing the layer"),
    ]),
    // simulation
    fx!("shatter", ["shatterfx", "explode", "explosion"], Native, "simulation", "Shatter: breaks the layer into shards that fly apart with gravity and spin (animate time or progress)", [
        ps!("pattern", Enum(&["glass", "squares", "bricks", "triangles"]), S("glass"), "Pattern"),
        p!("size", Num, N(60.0), 4.0, 2000.0, U::Px, "Piece size px", ["repetitions"]),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Force center (comp px)", ["force"]),
        p!("radius", Num, N(400.0), 1.0, 1e5, U::Px, "Force radius px"),
        p!("strength", Num, N(900.0), -1e5, 1e5, U::Px, "Force strength px/s"),
        p!("gravity", Num, N(900.0), -1e5, 1e5, U::Px, "Gravity px/s2"),
        p!("spin", Num, N(360.0), -1e4, 1e4, U::Deg, "Rotation speed deg/s"),
        p!("time", Num, N(-1.0), -1.0, 1e4, U::Sec, "Time since the break s (-1 = the layer's time)"),
        p!("at", Num, N(0.0), 0.0, 1e4, U::Sec, "Break time (layer time s)"),
        p!("depth", Num, N(0.6), 0.0, 1.0, U::Frac, "Shading of turning pieces"),
    ]),
    fx!("carddance", ["card dance", "cards", "cardgrid"], Native, "simulation", "Card Dance: a grid of cards that move, turn and scale by a gradient layer's brightness (or the layer's own)", [
        ps!("rows", Num, N(10.0), "Rows (1-60)"),
        ps!("cols", Num, N(16.0), "Columns (1-60)", ["columns"]),
        ps!("map", Str, S(""), "Gradient layer (id or name; empty = this layer's brightness)", ["gradient"]),
        p!("x", Num, N(0.0), -1e5, 1e5, U::Px, "X position x map", ["xposition"]),
        p!("y", Num, N(0.0), -1e5, 1e5, U::Px, "Y position x map", ["yposition"]),
        p!("z", Num, N(0.0), -1e5, 1e5, U::Px, "Z position x map", ["zposition"]),
        p!("rotX", Num, N(0.0), -INF, INF, U::Deg, "X rotation x map", ["xrotation"]),
        p!("rotY", Num, N(0.0), -INF, INF, U::Deg, "Y rotation x map", ["yrotation"]),
        p!("rotZ", Num, N(0.0), -INF, INF, U::Deg, "Z rotation x map", ["zrotation"]),
        p!("scale", Num, N(0.0), -10.0, 10.0, U::None, "Extra scale x map"),
        p!("gap", Num, N(0.0), 0.0, 0.9, U::Frac, "Gap between cards"),
        p!("shading", Num, N(0.5), 0.0, 1.0, U::Frac, "Shading of turned cards"),
    ]),
    fx!("caustics", ["causticsfx", "watercaustics", "underwater"], Native, "simulation", "Caustics: the layer seen through a moving water surface, with caustic light patterns", [
        ps!("map", Str, S(""), "Water surface layer (id or name; empty = moving waves)", ["surface"]),
        p!("scale", Num, N(160.0), 4.0, 1e5, U::Px, "Wave size px"),
        p!("height", Num, N(0.6), 0.0, 4.0, U::None, "Wave height"),
        p!("speed", Num, N(0.4), -20.0, 20.0, U::None, "Wave evolution per second"),
        p!("refraction", Num, N(24.0), 0.0, 500.0, U::Px, "Refraction px"),
        p!("caustics", Num, N(0.8), 0.0, 4.0, U::None, "Caustic strength", ["causticstrength"]),
        p!("color", Color, C("#7fd8ff"), -INF, INF, U::None, "Surface color"),
        p!("tint", Num, N(0.15), 0.0, 1.0, U::Frac, "Surface opacity"),
    ]),
    fx!("waveworld", ["wave world", "waterwaves", "wavesim"], Native, "simulation", "Wave World: water waves from one or two producers, as a height map (for displacement, caustics, card dance) or shaded water", [
        p!("producer", Vec2, Center, -INF, INF, U::Px, "Producer 1 (comp px)", ["producer1"]),
        p!("producer2", Vec2, V(-1.0, -1.0), -INF, INF, U::Px, "Producer 2 (comp px; -1,-1 = none)"),
        p!("frequency", Num, N(1.0), 0.01, 30.0, U::Hz, "Waves per second"),
        p!("speed", Num, N(300.0), 1.0, 1e5, U::Px, "Wave speed px/s"),
        p!("damping", Num, N(0.002), 0.0, 0.1, U::None, "Damping per px"),
        p!("amplitude", Num, N(1.0), 0.0, 10.0, U::None, "Amplitude"),
        ps!("view", Enum(&["height", "shaded"]), S("height"), "Height map (gray) or shaded water"),
        p!("color", Color, C("#1f6fbf"), -INF, INF, U::None, "Water color (shaded)"),
    ]),
    fx!("ballaction", ["ccballaction", "balls", "dotgrid"], Native, "simulation", "Ball Action: the layer as a grid of shaded balls that scatter and twist", [
        p!("spacing", Num, N(16.0), 2.0, 500.0, U::Px, "Grid spacing px"),
        p!("size", Num, N(0.9), 0.1, 3.0, U::None, "Ball size (of the spacing)"),
        p!("scatter", Num, N(0.0), 0.0, 5000.0, U::Px, "Scatter px"),
        p!("twist", Num, N(0.0), -INF, INF, U::Deg, "Twist angle"),
        p!("rotation", Num, N(0.0), -INF, INF, U::Deg, "Rotation around the center"),
        p!("instability", Num, N(0.0), 0.0, 1.0, U::Frac, "Instability (jitter over time)"),
    ]),
    fx!("pixelpolly", ["ccpixelpolly", "polly", "breakapart"], Native, "simulation", "Pixel Polly: breaks the layer into polygons that fall away with gravity and spin", [
        p!("force", Num, N(300.0), -1e4, 1e4, U::Px, "Force px/s from the center"),
        p!("gravity", Num, N(600.0), -1e5, 1e5, U::Px, "Gravity px/s2"),
        p!("spin", Num, N(120.0), -1e4, 1e4, U::Deg, "Spinning deg/s"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Force center (comp px)"),
        p!("random", Num, N(0.5), 0.0, 1.0, U::Frac, "Direction and speed randomness"),
        p!("grid", Num, N(40.0), 4.0, 1000.0, U::Px, "Grid spacing px", ["gridspacing"]),
        ps!("shape", Enum(&["triangles", "squares"]), S("triangles"), "Object"),
        p!("at", Num, N(0.0), 0.0, 1e4, U::Sec, "Start time (layer time s)", ["starttime"]),
    ]),
    fx!("scatterize", ["ccscatterize", "disintegrate", "dissolveparticles"], Native, "simulation", "Scatterize: the layer dissolves into scattered dust (Thanos-style disintegration; animate amount)", [
        p!("amount", Num, N(0.0), 0.0, 1000.0, U::Px, "Scatter amount px (animate 0 -> 400)", ["scatter"]),
        p!("direction", Num, N(30.0), -INF, INF, U::Deg, "Drift direction"),
        p!("twist", Num, N(0.0), -INF, INF, U::Deg, "Twist"),
        p!("sweep", Num, N(0.0), 0.0, 1.0, U::Frac, "Sweep: grains leave from one side first (0 = all together)"),
        p!("grain", Num, N(2.0), 1.0, 20.0, U::Px, "Grain size px"),
    ]),
    fx!("drizzle", ["ccdrizzle", "raindrops", "puddle"], Native, "simulation", "Drizzle: raindrops falling on water, rings rippling the layer", [
        p!("rate", Num, N(10.0), 0.0, 500.0, U::None, "Drops per second", ["driprate"]),
        p!("life", Num, N(1.5), 0.05, 30.0, U::Sec, "Ring life s", ["longevity"]),
        p!("speed", Num, N(120.0), 1.0, 1e4, U::Px, "Ring spread px/s", ["spreading"]),
        p!("height", Num, N(8.0), 0.0, 500.0, U::Px, "Displacement px", ["displacement"]),
        p!("light", Num, N(0.5), 0.0, 3.0, U::None, "Light on the rings"),
    ]),
    fx!("hair", ["cchair", "fur", "grass"], Native, "simulation", "Hair: strands grow out of the layer (fur, grass, fuzzy type) and sway", [
        p!("length", Num, N(40.0), 1.0, 2000.0, U::Px, "Length px"),
        p!("thickness", Num, N(1.5), 0.2, 50.0, U::Px, "Thickness px"),
        p!("density", Num, N(0.5), 0.01, 4.0, U::None, "Density"),
        p!("weight", Num, N(0.3), -2.0, 2.0, U::None, "Weight (droop)"),
        p!("wind", Num, N(0.3), 0.0, 3.0, U::None, "Sway"),
        p!("angle", Num, N(-90.0), -INF, INF, U::Deg, "Growth direction (-90 = up)"),
        ps!("paint", Enum(&["over", "replace"]), S("over"), "Over the layer, or strands alone"),
    ]),
    fx!("mercury", ["ccmrmercury", "mrmercury", "liquidblobs", "metaballs"], Native, "simulation", "Mr. Mercury: liquid metal blobs pour out of the layer and drip with gravity", [
        p!("producer", Vec2, Center, -INF, INF, U::Px, "Producer (comp px)"),
        p!("radius", Num, N(120.0), 0.0, 1e4, U::Px, "Producer radius px"),
        p!("rate", Num, N(6.0), 0.0, 200.0, U::None, "Blobs per second", ["birthrate"]),
        p!("life", Num, N(2.5), 0.1, 60.0, U::Sec, "Blob life s", ["longevity"]),
        p!("velocity", Num, N(220.0), 0.0, 1e4, U::Px, "Velocity px/s"),
        p!("gravity", Num, N(500.0), -1e5, 1e5, U::Px, "Gravity px/s2"),
        p!("size", Num, N(36.0), 1.0, 2000.0, U::Px, "Blob size px", ["bloblsize"]),
        p!("light", Num, N(1.0), 0.0, 3.0, U::None, "Light"),
        ps!("paint", Enum(&["over", "replace"]), S("over"), "Over the layer, or blobs alone"),
    ]),
    // stylize
    fx!("burnfilm", ["ccburnfilm", "filmburn", "burn"], Native, "stylize", "Burn Film: the layer burns away in glowing holes (animate burn 0 -> 100)", [
        p!("burn", Num, N(0.0), 0.0, 100.0, U::Pct, "Burn %"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Where it starts (comp px)"),
        p!("scale", Num, N(220.0), 4.0, 1e5, U::Px, "Burn pattern size px"),
        p!("edge", Num, N(0.06), 0.0, 0.5, U::Frac, "Glowing edge width"),
        p!("color", Color, C("#ff7a18"), -INF, INF, U::None, "Edge color"),
    ]),
    fx!("coloremboss", ["colouremboss", "embosscolor"], Native, "stylize", "Color Emboss: emboss that keeps the layer's colors", [
        p!("angle", Num, N(45.0), -INF, INF, U::Deg, "Direction"),
        p!("relief", Num, N(2.0), 0.0, 50.0, U::Px, "Relief px"),
        p!("contrast", Num, N(1.5), 0.0, 20.0, U::None, "Contrast"),
    ]),
    fx!("smoothie", ["ccmrsmoothie", "mrsmoothie", "colorsmear"], Native, "stylize", "Mr. Smoothie: remaps the layer's colors from the colors along a line through it (liquid psychedelic looks)", [
        ps!("by", Enum(&["luma", "hue", "red", "green", "blue", "alpha"]), S("luma"), "Property that picks the color"),
        p!("from", Vec2, V(0.1, 0.5), -INF, INF, U::Frac, "Sample line start (fraction of the layer)", ["pointa"]),
        p!("to", Vec2, V(0.9, 0.5), -INF, INF, U::Frac, "Sample line end", ["pointb"]),
        p!("phase", Num, N(0.0), -INF, INF, U::Deg, "Phase (animate to flow)"),
        p!("amount", Num, N(1.0), 0.0, 1.0, U::Frac, "Blend with original"),
    ]),
    fx!("repetile", ["ccrepetile", "expandtile"], Native, "stylize", "RepeTile: grows the layer by repeating it out from its edges", [
        p!("left", Num, N(0.0), 0.0, 1e4, U::Px, "Expand left px"),
        p!("right", Num, N(0.0), 0.0, 1e4, U::Px, "Expand right px"),
        p!("up", Num, N(0.0), 0.0, 1e4, U::Px, "Expand up px"),
        p!("down", Num, N(0.0), 0.0, 1e4, U::Px, "Expand down px"),
        ps!("tiling", Enum(&["repeat", "unfold", "brick"]), S("repeat"), "Tiling"),
    ]),
    fx!("texturize", ["texturizefx", "texture"], Native, "stylize", "Texturize: presses another layer's texture into this one as relief (paper, canvas, concrete)", [
        ps!("map", Str, S(""), "Texture layer (id or name)", ["texture"]),
        p!("angle", Num, N(135.0), -INF, INF, U::Deg, "Light direction"),
        p!("contrast", Num, N(1.0), 0.0, 4.0, U::None, "Texture contrast"),
        ps!("placement", Enum(&["tile", "center", "stretch"]), S("stretch"), "Placement (the texture is read where it sits in the comp; tile repeats it)"),
    ]),
    // keying & matte
    fx!("diffkey", ["colordifferencekey", "colordiffkey", "colourdifferencekey"], Native, "keying", "Color Difference Key: a key by how much the key color channel stands above the others (blue/green screens with fine hair)", [
        p!("color", Color, C("#00b140"), -INF, INF, U::None, "Key color"),
        p!("black", Num, N(0.05), 0.0, 1.0, U::Frac, "Matte black point"),
        p!("white", Num, N(0.45), 0.0, 1.0, U::Frac, "Matte white point"),
        p!("gamma", Num, N(1.0), 0.1, 5.0, U::None, "Matte gamma"),
        ps!("view", Enum(&["final", "matte"]), S("final"), "View"),
    ]),
    fx!("differencematte", ["diffmatte", "cleanplate", "differencekey"], Native, "keying", "Difference Matte: keys out what matches a clean plate layer (the same shot without the subject)", [
        ps!("plate", Str, S(""), "Clean plate layer (id or name)", ["difference", "background"]),
        p!("tolerance", Num, N(0.1), 0.0, 1.0, U::Frac, "Matching tolerance"),
        p!("soft", Num, N(0.1), 0.0, 1.0, U::Frac, "Matching softness", ["softness"]),
        p!("blur", Num, N(1.0), 0.0, 50.0, U::Px, "Blur before difference px"),
    ]),
    fx!("wireremoval", ["ccsimplewireremoval", "wireremove", "rigremoval"], Native, "keying", "Simple Wire Removal: paints out a thin line (a wire, a rig, a crack) between two points", [
        p!("a", Vec2, V(400.0, 200.0), -INF, INF, U::Px, "Point A (comp px)", ["pointa"]),
        p!("b", Vec2, V(1400.0, 300.0), -INF, INF, U::Px, "Point B (comp px)", ["pointb"]),
        p!("thickness", Num, N(6.0), 0.5, 500.0, U::Px, "Thickness px"),
        p!("slope", Num, N(0.5), 0.0, 1.0, U::Frac, "Edge feather"),
    ]),
    fx!("refinematte", ["refinesoftmatte", "refinehardmatte", "refineedge", "matterefine"], Native, "keying", "Refine Matte: smooths, feathers, chokes and contrasts the layer's edge and removes the old background's color from it", [
        p!("smooth", Num, N(1.0), 0.0, 50.0, U::Px, "Smooth px"),
        p!("feather", Num, N(1.0), 0.0, 100.0, U::Px, "Feather px"),
        p!("choke", Num, N(0.0), -50.0, 50.0, U::Px, "Choke px (negative spreads)"),
        p!("contrast", Num, N(0.0), 0.0, 1.0, U::Frac, "Contrast"),
        p!("decontaminate", Num, N(1.0), 0.0, 1.0, U::Frac, "Decontaminate edge colors", ["decontam"]),
    ]),
    fx!("rotobrush", ["roto", "rotobrushfx", "segment", "subjectmatte"], Native, "keying", "Roto Brush (color-model): separates a subject from its background by sample strokes; best where the colors differ (link the points to tracked nulls to follow motion)", [
        ps!("fg", Str, S(""), "Foreground strokes: points 'x,y x,y ...' in comp px on the subject"),
        ps!("bg", Str, S(""), "Background strokes: points 'x,y ...' on the background"),
        p!("radius", Num, N(12.0), 1.0, 500.0, U::Px, "Sample radius px around each point"),
        p!("spatial", Num, N(0.3), 0.0, 1.0, U::Frac, "Weight of nearness to the strokes"),
        p!("smooth", Num, N(2.0), 0.0, 50.0, U::Px, "Edge smoothing px"),
        p!("feather", Num, N(1.0), 0.0, 100.0, U::Px, "Feather px"),
        p!("shift", Num, N(0.0), -1.0, 1.0, U::Frac, "Shift edge (positive grows the subject)"),
        ps!("view", Enum(&["final", "matte"]), S("final"), "View"),
    ]),
    fx!("contentfill", ["contentawarefill", "cafill", "removeobject", "inpaint", "objectremoval"], Native, "utility", "Content-Aware Fill: removes what's inside a mask (or the layer's transparent holes) and fills it from its surroundings", [
        ps!("area", Str, S("m1"), "The area to fill: a mask expression (m1, m1+m2); track the mask to follow the object", ["fill", "fillarea"]),
        ps!("method", Enum(&["edge", "surface", "object"]), S("surface"), "edge: smooth blend of the border; surface: plus the surface's grain; object: patches of nearby texture"),
        p!("expand", Num, N(4.0), 0.0, 200.0, U::Px, "Grow the area px"),
        p!("seed", Num, N(1.0), 0.0, 1e6, U::None, "Texture seed (object)"),
    ]),
    fx!("matchgrain", ["grainmatch", "match grain"], Native, "noise", "Match Grain: adds grain as strong as another layer's (so inserts match the plate)", [
        ps!("from", Str, S(""), "Layer to match (id or name)", ["source"]),
        p!("intensity", Num, N(1.0), 0.0, 5.0, U::None, "Intensity"),
        p!("size", Num, N(1.0), 0.5, 10.0, U::Px, "Grain size px"),
    ]),
    // transitions
    fx!("glasswipe", ["ccglasswipe"], Native, "transition", "Glass Wipe: a refracting glassy edge dissolves the layer (by its own brightness)", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("soft", Num, N(0.15), 0.0, 1.0, U::Frac, "Softness"),
        p!("displace", Num, N(40.0), 0.0, 1000.0, U::Px, "Displacement px"),
    ]),
    fx!("radialscalewipe", ["ccradialscalewipe", "bulgewipe"], Native, "transition", "Radial Scale Wipe: a circle opens with a magnifying lens rim", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        ps!("reverse", Bool, B(false), "Reverse (closes instead)"),
    ]),
    fx!("scalewipe", ["ccscalewipe", "stretchwipe"], Native, "transition", "Scale Wipe: the layer stretches out of view from one edge", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %", ["stretch"]),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("direction", Num, N(90.0), -INF, INF, U::Deg, "Direction"),
    ]),
    fx!("twister", ["cctwister", "twistwipe"], Native, "transition", "Twister: the layer twists like a ribbon and turns away", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("center", Vec2, Center, -INF, INF, U::Px, "Center (comp px)"),
        p!("axis", Num, N(0.0), -INF, INF, U::Deg, "Axis angle"),
        p!("backside", Color, C("#000000"), -INF, INF, U::None, "Backside color"),
        ps!("shading", Bool, B(true), "Shading"),
    ]),
    fx!("warpomatic", ["ccwarpomatic", "warpwipe"], Native, "transition", "WarpoMatic: the layer warps through noise and dissolves away", [
        p!("completion", Num, N(0.0), 0.0, 100.0, U::Pct, "Transition completion %"),
        p!("warp", Num, N(60.0), 0.0, 2000.0, U::Px, "Warp amount px"),
        p!("smoothness", Num, N(120.0), 4.0, 1e5, U::Px, "Noise size px"),
        p!("soft", Num, N(0.1), 0.0, 1.0, U::Frac, "Edge softness"),
    ]),
    // time (evaluated by the compositor)
    fx!("timewarp", ["timewarpfx", "retime"], Native, "time", "Timewarp: plays the layer at another speed, blending frames (slow motion inside precomps and effects stacks)", [
        p!("speed", Num, N(50.0), -1000.0, 1000.0, U::Pct, "Speed % (animate for ramps)"),
        ps!("method", Enum(&["blend", "frames"]), S("blend"), "Blend neighbouring frames, or whole frames"),
    ]),
    fx!("timedisplacement", ["timedisplace", "timeslice"], Native, "time", "Time Displacement: every pixel from another moment, picked by a map's brightness (slit-scan, melting time)", [
        ps!("map", Str, S(""), "Map layer (id or name; empty = this layer's brightness): white = later, black = earlier", []),
        p!("max", Num, N(0.5), 0.0, 10.0, U::Sec, "Max displacement s", ["maxdisplacement"]),
        ps!("levels", Num, N(6.0), "Time steps each way (1-12; more = smoother, slower)"),
    ]),
    // immersive video (VR / 360)
    fx!("vrconverter", ["vrreframe", "reframe360", "equirecttoflat", "vrview"], Native, "immersive", "VR Converter: a flat view (pan, tilt, roll, field of view) out of 360 equirectangular footage (reframe 360 shots)", [
        p!("pan", Num, N(0.0), -INF, INF, U::Deg, "Pan (yaw)"),
        p!("tilt", Num, N(0.0), -90.0, 90.0, U::Deg, "Tilt (pitch)"),
        p!("roll", Num, N(0.0), -INF, INF, U::Deg, "Roll"),
        p!("fov", Num, N(90.0), 5.0, 170.0, U::Deg, "Field of view", ["fieldofview"]),
    ]),
    fx!("vrrotate", ["vrrotatesphere", "rotatesphere", "rotate360"], Native, "immersive", "VR Rotate Sphere: turns 360 equirectangular footage (level the horizon, aim the start view)", [
        p!("pan", Num, N(0.0), -INF, INF, U::Deg, "Pan (yaw)"),
        p!("tilt", Num, N(0.0), -INF, INF, U::Deg, "Tilt (pitch)"),
        p!("roll", Num, N(0.0), -INF, INF, U::Deg, "Roll"),
    ]),
    fx!("vrplane", ["vrplanetosphere", "planetosphere", "flatto360"], Native, "immersive", "VR Plane to Sphere: places the flat layer onto a 360 equirectangular frame (titles and graphics for 360 video)", [
        p!("pan", Num, N(0.0), -INF, INF, U::Deg, "Where it sits: pan"),
        p!("tilt", Num, N(0.0), -90.0, 90.0, U::Deg, "Where it sits: tilt"),
        p!("fov", Num, N(60.0), 5.0, 170.0, U::Deg, "Width it covers (field of view)"),
    ]),
    fx!("denoise", ["hqdn3d"], Ff, "ffmpeg", "Video denoise (FFmpeg hqdn3d)", [ps!("strength", Num, N(4.0), "Strength 0-20")]),
    fx!("stabilize", ["deshake"], Ff, "ffmpeg", "Quick stabilize while decoding (FFmpeg deshake); the Warp Stabilizer (`stabilize <clip>`, effect warpstab) is much better", [ps!("strength", Num, N(16.0), "Search range px")]),
    fx!("deinterlace", ["bwdif", "yadif"], Ff, "ffmpeg", "Deinterlace (FFmpeg bwdif)", []),
    fx!("deflicker", [], Ff, "ffmpeg", "Remove brightness flicker", [ps!("size", Num, N(5.0), "Frames averaged")]),
    fx!("ff", ["ffmpeg", "vf"], Ff, "ffmpeg", "Raw FFmpeg video filter chain (escape hatch)", [ps!("filter", Str, S(""), "Filter chain e.g. 'eq=gamma=1.2,unsharp'", ["f", "chain"])]),
];

pub static AUDIO_EFFECTS: &[EffectDef] = &[
    fx!("eq", ["equalizer", "tone"], Audio, "audio", "3-band EQ", [
        pr!("bass", 0.0, -24.0, 24.0, "Low shelf gain dB (100Hz)"),
        pr!("mid", 0.0, -24.0, 24.0, "Mid gain dB (1kHz)"),
        pr!("treble", 0.0, -24.0, 24.0, "High shelf gain dB (8kHz)"),
    ]),
    fx!("highpass", ["hpf", "lowcut"], Audio, "audio", "High-pass filter", [pr!("freq", 80.0, 10.0, 20000.0, "Cutoff Hz")]),
    fx!("lowpass", ["lpf", "highcut", "muffle"], Audio, "audio", "Low-pass filter", [pr!("freq", 12000.0, 20.0, 20000.0, "Cutoff Hz")]),
    fx!("compress", ["compressor", "comp"], Audio, "audio", "Dynamic range compressor", [
        pr!("threshold", -18.0, -60.0, 0.0, "Threshold dB"),
        pr!("ratio", 4.0, 1.0, 20.0, "Ratio"),
        pr!("attack", 20.0, 0.01, 2000.0, "Attack ms"),
        pr!("release", 250.0, 0.01, 9000.0, "Release ms"),
        pr!("makeup", 0.0, 0.0, 36.0, "Makeup gain dB"),
    ]),
    fx!("limiter", ["limit"], Audio, "audio", "Peak limiter", [pr!("limit", -1.0, -24.0, 0.0, "Ceiling dBFS"), pr!("truepeak", 0.0, 0.0, 1.0, "1 = limit true (inter-sample) peaks, 4x oversampled, for -1 dBTP delivery")]),
    fx!("multiband", ["mbcomp", "multibandcompressor"], Audio, "audio", "3-band compressor (crossovers low/high)", [pr!("low", 200.0, 40.0, 2000.0, "Low/mid crossover Hz"), pr!("high", 3000.0, 500.0, 16000.0, "Mid/high crossover Hz"), pr!("threshold", -24.0, -60.0, 0.0, "Threshold dB"), pr!("ratio", 3.0, 1.0, 20.0, "Ratio")]),
    fx!("declip", ["adeclip", "clipfix"], Audio, "audio", "Repair clipped peaks", []),
    fx!("stereo", ["stereotools", "width", "balance"], Audio, "audio", "Stereo tools: mid/side width, balance, phase invert", [pr!("width", 1.0, 0.0, 3.0, "Side level (0 = mono, 1 = unchanged)"), pr!("balance", 0.0, -1.0, 1.0, "Balance -1 left .. 1 right"), pr!("invertl", 0.0, 0.0, 1.0, "1 = invert the left channel's phase"), pr!("invertr", 0.0, 0.0, 1.0, "1 = invert the right channel's phase")]),
    fx!("gate", ["noisegate"], Audio, "audio", "Noise gate", [pr!("threshold", -45.0, -80.0, 0.0, "Threshold dB")]),
    fx!("denoise", ["noisereduction", "nr", "afftdn"], Audio, "audio", "FFT noise reduction", [pr!("amount", 12.0, 0.0, 97.0, "Reduction dB"), ps!("learn", Str, S(""), "Noise print: learn the noise from this quiet range a-b (seconds into the clip)")]),
    fx!("normalize", ["loudnorm", "loudness"], Audio, "audio", "EBU R128 loudness normalization", [pr!("lufs", -14.0, -70.0, -5.0, "Target LUFS"), pr!("tp", -1.0, -9.0, 0.0, "True peak dBTP")]),
    fx!("reverb", ["room"], Audio, "audio", "Convolution reverb with synthesized impulse responses (type=echo: the light three-echo reverb)", [pr!("amount", 0.3, 0.0, 1.0, "Wet amount 0-1"), pr!("size", 0.5, 0.0, 1.0, "Room size 0-1"), ps!("type", Enum(&["room", "hall", "plate", "booth", "echo"]), S("room"), "Space")]),
    fx!("echo", ["delay"], Audio, "audio", "Echo", [pr!("delay", 300.0, 1.0, 5000.0, "Delay ms"), pr!("decay", 0.4, 0.0, 1.0, "Decay 0-1")]),
    fx!("pitch", ["pitchshift"], Audio, "audio", "Pitch shift (keeps tempo)", [pr!("semitones", 0.0, -24.0, 24.0, "Semitones")]),
    fx!("deess", ["deesser"], Audio, "audio", "De-esser", [pr!("amount", 0.5, 0.0, 1.0, "Intensity 0-1")]),
    fx!("voice", ["enhance", "voiceenhance", "podcast"], Audio, "audio", "Voice enhancement chain (HPF + denoise + compress + presence)", [pr!("amount", 1.0, 0.0, 1.0, "Intensity 0-1")]),
    fx!("telephone", ["phone", "radio"], Audio, "audio", "Telephone / radio band-pass", []),
    fx!("peq", ["parametric", "parametriceq", "eq3"], Audio, "audio", "Parametric EQ: three bell bands (freq Hz, gain dB, q)", [
        pr!("f1", 200.0, 20.0, 20000.0, "Band 1 frequency Hz"),
        pr!("g1", 0.0, -30.0, 30.0, "Band 1 gain dB"),
        pr!("q1", 1.0, 0.1, 20.0, "Band 1 width (Q)"),
        pr!("f2", 1000.0, 20.0, 20000.0, "Band 2 frequency Hz"),
        pr!("g2", 0.0, -30.0, 30.0, "Band 2 gain dB"),
        pr!("q2", 1.0, 0.1, 20.0, "Band 2 width (Q)"),
        pr!("f3", 5000.0, 20.0, 20000.0, "Band 3 frequency Hz"),
        pr!("g3", 0.0, -30.0, 30.0, "Band 3 gain dB"),
        pr!("q3", 1.0, 0.1, 20.0, "Band 3 width (Q)"),
        ps!("bands", Str, S(""), "Up to 8 bands 'f,g,q,type ...' (type bell|lowshelf|highshelf|highpass|lowpass); replaces f1..q3"),
    ]),
    fx!("bassboost", ["bass", "lowshelf"], Audio, "audio", "Bass boost (low shelf)", [pr!("gain", 6.0, -30.0, 30.0, "Gain dB"), pr!("freq", 120.0, 20.0, 1000.0, "Shelf frequency Hz")]),
    fx!("gain", ["amplify", "volume"], Audio, "audio", "Static gain stage", [pr!("db", 0.0, -60.0, 30.0, "Gain dB")]),
    fx!("chorus", [], Audio, "audio", "Chorus (thicker, doubled sound)", [pr!("depth", 0.5, 0.0, 1.0, "Depth 0-1"), pr!("mix", 0.5, 0.0, 1.0, "Wet amount 0-1")]),
    fx!("flanger", [], Audio, "audio", "Flanger (jet sweep)", [pr!("depth", 2.0, 0.0, 10.0, "Sweep depth ms"), pr!("speed", 0.5, 0.1, 10.0, "Sweep speed Hz")]),
    fx!("phaser", [], Audio, "audio", "Phaser", [pr!("speed", 0.5, 0.1, 2.0, "Speed Hz"), pr!("decay", 0.4, 0.0, 0.99, "Feedback 0-0.99")]),
    fx!("tremolo", [], Audio, "audio", "Tremolo (volume wobble)", [pr!("freq", 5.0, 0.1, 20000.0, "Rate Hz"), pr!("depth", 0.5, 0.0, 1.0, "Depth 0-1")]),
    fx!("vibrato", [], Audio, "audio", "Vibrato (pitch wobble)", [pr!("freq", 5.0, 0.1, 20000.0, "Rate Hz"), pr!("depth", 0.5, 0.0, 1.0, "Depth 0-1")]),
    fx!("distortion", ["overdrive", "saturate", "softclip"], Audio, "audio", "Distortion / saturation", [pr!("amount", 0.5, 0.0, 1.0, "Drive 0-1")]),
    fx!("bitcrush", ["crusher", "lofi"], Audio, "audio", "Bit crusher (lo-fi)", [pr!("bits", 8.0, 1.0, 16.0, "Bit depth 1-16"), pr!("downsample", 1.0, 1.0, 250.0, "Sample-rate reduction factor 1-250")]),
    fx!("widen", ["stereowiden", "extrastereo", "wide"], Audio, "audio", "Stereo widener (1 = unchanged, 0 = mono)", [pr!("amount", 1.6, 0.0, 4.0, "Width 0-4")]),
    fx!("mono", ["tomono", "downmix"], Audio, "audio", "Sum to mono (both channels)", []),
    fx!("swap", ["swapchannels", "channelswap"], Audio, "audio", "Swap left and right channels", []),
    fx!("dehum", ["humremove", "hum"], Audio, "audio", "Remove mains hum (notches at the hum frequency and its harmonics)", [pr!("freq", 50.0, 50.0, 60.0, "Hum frequency: 50 (Europe/Asia) or 60 (Americas)"), pr!("harmonics", 4.0, 1.0, 8.0, "Harmonics to notch 1-8")]),
    fx!("declick", ["declicker", "crackle"], Audio, "audio", "Remove clicks and crackle", []),
    fx!("exciter", ["presence", "brilliance"], Audio, "audio", "Harmonic exciter (adds brightness and presence)", [pr!("amount", 1.0, 0.0, 10.0, "Amount 0-10"), pr!("freq", 7500.0, 2000.0, 12000.0, "Above this frequency Hz")]),
    fx!("autogain", ["dynaudnorm", "leveler", "levelling", "speechnorm"], Audio, "audio", "Dynamic leveler: evens out loud and quiet passages", [pr!("strength", 0.5, 0.0, 1.0, "Strength 0-1")]),
    fx!("ff", ["ffmpeg", "af"], Audio, "audio", "Raw FFmpeg audio filter chain", [ps!("filter", Str, S(""), "Filter chain e.g. 'aecho=0.8:0.9:500:0.3'", ["f", "chain"])]),
];

pub fn effect(name: &str) -> Option<&'static EffectDef> {
    let l = name.to_ascii_lowercase().replace(['-', '_'], "");
    EFFECTS.iter().find(|e| e.name == l || e.alias.contains(&l.as_str()))
}

/// Properties accepted by an effect, including shared color-grade controls.
pub fn effect_params(def: &'static EffectDef) -> Vec<&'static P> {
    let mut params: Vec<&'static P> = def.params.iter().collect();
    if def.engine == Engine::Audio && !def.params.iter().any(|p| p.name == "mix") {
        params.push(&AFX_MIX);
    }
    if windowable(def) {
        if !def.params.iter().any(|p| p.name == "mask") {
            params.push(&COLOR_FX_MASK);
        }
        if !def.params.iter().any(|p| p.name == "mix") {
            params.push(&COLOR_FX_MIX);
        }
        params.push(&FX_PARALLEL);
        params.push(&FX_LAYER);
        params.push(&FX_COMPOSITE);
        params.push(&FX_NODE);
    }
    params
}

pub fn audio_effect(name: &str) -> Option<&'static EffectDef> {
    let l = name.to_ascii_lowercase().replace(['-', '_'], "");
    AUDIO_EFFECTS.iter().find(|e| e.name == l || e.alias.contains(&l.as_str()))
}

// ---------------------------------------------------------------- transitions

pub struct TransDef {
    pub name: &'static str,
    pub alias: &'static [&'static str],
    pub desc: &'static str,
    pub params: &'static [P],
}

macro_rules! tr {
    ($n:expr, [$($a:expr),*], $desc:expr, [$($p:expr),* $(,)?]) => {
        TransDef { name: $n, alias: &[$($a),*], desc: $desc, params: &[$($p),*] }
    };
}

const DIRS: &[&str] = &["left", "right", "up", "down"];

pub static TRANSITIONS: &[TransDef] = &[
    tr!("dissolve", ["crossfade", "cross", "fade", "xfade", "mix", "crossdissolve"], "Cross dissolve", []),
    tr!("dip", ["diptocolor"], "Dip through a color", [ps!("color", Color, C("#000000"), "Dip color")]),
    tr!("fadeblack", ["diptoblack", "black"], "Dip to black", []),
    tr!("fadewhite", ["diptowhite", "white"], "Dip to white", []),
    tr!("wipe", ["linearwipe"], "Linear wipe", [ps!("dir", Enum(DIRS), S("left"), "Direction the edge travels toward"), ps!("soft", Num, N(0.08), "Edge softness 0-1")]),
    tr!("slide", ["cover"], "Incoming clip slides in over outgoing", [ps!("dir", Enum(DIRS), S("left"), "Direction of motion")]),
    tr!("push", [], "Incoming clip pushes outgoing out", [ps!("dir", Enum(DIRS), S("left"), "Direction of motion")]),
    tr!("reveal", ["uncover"], "Outgoing clip slides away revealing incoming", [ps!("dir", Enum(DIRS), S("left"), "Direction of motion")]),
    tr!("zoom", ["zoomin", "crosszoom"], "Zoom through with blur", [ps!("amount", Num, N(1.5), "Zoom factor")]),
    tr!("zoomout", [], "Outgoing shrinks away revealing incoming", []),
    tr!("iris", ["circle", "circleopen", "irisround"], "Circle reveal", [ps!("soft", Num, N(0.05), "Edge softness")]),
    tr!("irisclose", ["circleclose"], "Circle closes onto incoming", [ps!("soft", Num, N(0.05), "Edge softness")]),
    tr!("diamond", ["irisdiamond"], "Diamond reveal", [ps!("soft", Num, N(0.05), "Edge softness")]),
    tr!("clock", ["radial", "clockwipe"], "Clock wipe", [ps!("soft", Num, N(0.02), "Edge softness")]),
    tr!("barn", ["barndoor", "split"], "Barn doors open from the center", [ps!("dir", Enum(&["h", "v"]), S("h"), "Orientation"), ps!("soft", Num, N(0.04), "Edge softness")]),
    tr!("blinds", ["venetian"], "Venetian blinds", [ps!("count", Num, N(10.0), "Number of bands"), ps!("dir", Enum(&["h", "v"]), S("v"), "Band orientation")]),
    tr!("blur", ["blurdissolve", "hblur"], "Blur out / blur in", [ps!("amount", Num, N(40.0), "Peak blur px")]),
    tr!("whip", ["whippan", "swish"], "Fast whip pan with motion blur", [ps!("dir", Enum(DIRS), S("left"), "Direction of motion")]),
    tr!("spin", ["rotate"], "Spin & scale through", [ps!("turns", Num, N(0.5), "Rotation turns")]),
    tr!("flash", ["flashwhite", "lightning"], "Bright flash at the cut", [ps!("color", Color, C("#ffffff"), "Flash color")]),
    tr!("glitch", ["digital"], "Glitchy RGB/slice transition", []),
    tr!("pixelate", ["pixelize", "mosaic"], "Pixelate out and in", [ps!("size", Num, N(60.0), "Max block size px")]),
    tr!("luma", ["lumawipe"], "Luminance-based wipe", [ps!("soft", Num, N(0.1), "Softness"), ps!("invert", Bool, B(false), "Bright areas first")]),
    tr!("flip", ["cardflip", "flip3d"], "3D card flip", [ps!("dir", Enum(&["h", "v"]), S("h"), "Flip axis")]),
    tr!("cube", ["cubespin", "cube3d"], "3D cube spin: both clips are faces of a turning cube", [ps!("dir", Enum(DIRS), S("left"), "Direction the cube turns toward")]),
    tr!("blocks", ["blockdissolve", "randomblocks"], "Random blocks dissolve", [ps!("size", Num, N(48.0), "Block size px")]),
    tr!("checker", ["checkerwipe", "checkerboard"], "Checkerboard wipe", [ps!("count", Num, N(8.0), "Squares across")]),
    tr!("inset", ["boxwipe", "corner"], "Inset: incoming clip grows from a corner", [ps!("dir", Enum(&["tl", "tr", "bl", "br", "center"]), S("tl"), "Corner it grows from"), ps!("soft", Num, N(0.0), "Edge softness 0-1")]),
    tr!("irisbox", ["boxiris"], "Box iris from the center", [ps!("soft", Num, N(0.03), "Edge softness")]),
    tr!("iriscross", ["crossiris", "plus"], "Cross-shaped iris from the center", [ps!("soft", Num, N(0.03), "Edge softness")]),
    tr!("band", ["bandwipe", "bands"], "Band wipe: alternating bands slide in from both sides", [ps!("count", Num, N(8.0), "Number of bands"), ps!("dir", Enum(&["h", "v"]), S("h"), "Band orientation")]),
    tr!("filmdissolve", ["film", "gammadissolve"], "Film dissolve (linear-light, smoother highlights)", []),
    tr!("additive", ["additivedissolve", "burnin"], "Additive dissolve: both images add up at the middle", []),
    tr!("leak", ["lightleak", "leakwipe"], "Dissolve through a burst of light leaks", [ps!("color", Color, C("#ff7a18"), "Leak color")]),
    tr!("burn", ["filmburn", "fire"], "Film burn: the image burns away in noisy, glowing patches", [ps!("color", Color, C("#ff6a00"), "Burn glow color"), ps!("soft", Num, N(0.08), "Edge softness")]),
];

pub fn transition(name: &str) -> Option<(&'static TransDef, Vec<(&'static str, Val)>)> {
    let l = name.to_ascii_lowercase().replace(['-', '_'], "");
    if let Some(t) = TRANSITIONS.iter().find(|t| t.name == l || t.alias.contains(&l.as_str())) {
        return Some((t, vec![]));
    }
    // xfade-style compound names: wipeleft, slideup, smoothright, pushdown...
    for (prefix, base, extra_soft) in [("wipe", "wipe", false), ("smooth", "wipe", true), ("slide", "slide", false), ("push", "push", false), ("reveal", "reveal", false), ("whip", "whip", false), ("cover", "slide", false)] {
        if let Some(dir) = l.strip_prefix(prefix) {
            if DIRS.contains(&dir) {
                let def = TRANSITIONS.iter().find(|t| t.name == base).unwrap();
                let mut extras = vec![("dir", Val::S(dir.to_string()))];
                if extra_soft {
                    extras.push(("soft", Val::N(0.35)));
                }
                return Some((def, extras));
            }
        }
    }
    None
}

// ---------------------------------------------------------------- lookup & parsing

pub fn find<'a>(list: &'a [P], name: &str) -> Option<&'a P> {
    let l = name.to_ascii_lowercase();
    list.iter()
        .find(|p| p.name.eq_ignore_ascii_case(&l))
        .or_else(|| list.iter().find(|p| p.alias.iter().any(|a| a.eq_ignore_ascii_case(&l))))
}

/// Looks up a property for an item kind: kind-specific props first, then layer props.
pub fn item_prop(kind: ItemKind, name: &str) -> Option<&'static P> {
    find(item_props(kind), name).or_else(|| find(LAYER, name))
}

/// Closest names for "did you mean" hints.
pub fn suggest<'a>(cands: impl Iterator<Item = &'a str>, name: &str) -> Option<String> {
    let l = name.to_ascii_lowercase();
    let mut best: Option<(usize, &str)> = None;
    // fallback for abbreviations ('type' -> typeOut/typewriter, 'punchin' -> zoomPunchIn)
    let mut part: Vec<&str> = vec![];
    for c in cands {
        let cl = c.to_ascii_lowercase();
        let d = levenshtein(&l, &cl);
        if d <= 2.max(l.len() / 3) && best.map(|(bd, _)| d < bd).unwrap_or(true) {
            best = Some((d, c));
        }
        if l.len() >= 3 && (cl.starts_with(&l) || (l.len() >= 5 && cl.contains(&l))) && !part.contains(&c) {
            part.push(c);
        }
    }
    part.sort_by_key(|c| c.len());
    let mut out: Vec<&str> = best.map(|(_, c)| c).into_iter().collect();
    out.extend(part.into_iter().filter(|c| Some(*c) != best.map(|(_, b)| b)));
    // callers wrap the result as "Did you mean '{h}'?"
    (!out.is_empty()).then(|| out.into_iter().take(3).collect::<Vec<_>>().join("' or '"))
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Context for parsing values (positions relative to the comp).
#[derive(Clone, Copy, Debug)]
pub struct VCtx {
    pub cw: f64,
    pub ch: f64,
}

pub fn default_val(p: &P, cx: VCtx) -> Val {
    match p.d {
        N(n) => Val::N(n),
        V(x, y) => Val::V(x, y),
        C(c) => Val::C(super::value::Color::parse(c).unwrap_or(super::value::Color::TRANSPARENT)),
        S(s) => Val::S(s.to_string()),
        B(b) => Val::B(b),
        Center => Val::V(cx.cw / 2.0, cx.ch / 2.0),
        CompW => Val::N(cx.cw),
        CompH => Val::N(cx.ch),
    }
}

fn parse_scalar(p: &P, s: &str) -> Result<f64> {
    let s = s.trim();
    let l = s.to_ascii_lowercase();
    let (body, pct) = match l.strip_suffix('%') {
        Some(b) => (b, true),
        None => (l.as_str(), false),
    };
    let body = body.trim_end_matches("db").trim_end_matches("deg").trim_end_matches("px").trim_end_matches("ms").trim_end_matches("hz");
    let body = if p.u == U::Sec { body.trim_end_matches('s') } else { body };
    let body = if p.u == U::Mult { body.trim_end_matches('x') } else { body };
    let mut v: f64 = body.parse().map_err(|_| anyhow!("'{}' expects a number, got '{s}'", p.name))?;
    if pct && matches!(p.u, U::Frac | U::Mult) {
        v /= 100.0;
    }
    if !v.is_finite() {
        bail!("'{}' must be finite", p.name);
    }
    Ok(v)
}

fn pos_keyword(k: &str, cx: VCtx) -> Option<(f64, f64)> {
    let (w, h) = (cx.cw, cx.ch);
    let m = 0.08; // safe margin
    Some(match k {
        "center" | "middle" | "c" => (w / 2.0, h / 2.0),
        "top" | "top-center" | "topcenter" => (w / 2.0, h * (m + 0.04)),
        "bottom" | "bottom-center" | "bottomcenter" => (w / 2.0, h * (1.0 - m - 0.04)),
        "left" | "left-center" => (w * (m + 0.12), h / 2.0),
        "right" | "right-center" => (w * (1.0 - m - 0.12), h / 2.0),
        "top-left" | "topleft" | "tl" => (w * (m + 0.12), h * (m + 0.04)),
        "top-right" | "topright" | "tr" => (w * (1.0 - m - 0.12), h * (m + 0.04)),
        "bottom-left" | "bottomleft" | "bl" => (w * (m + 0.12), h * (1.0 - m - 0.04)),
        "bottom-right" | "bottomright" | "br" => (w * (1.0 - m - 0.12), h * (1.0 - m - 0.04)),
        "lower-third" | "lowerthird" | "lower" => (w * 0.3, h * 0.82),
        "upper-third" | "upperthird" | "upper" => (w / 2.0, h * 0.22),
        _ => return None,
    })
}

/// Parses a raw DSL value for property `p`.
pub fn parse_val(p: &P, raw: &str, cx: VCtx) -> Result<Val> {
    let s = raw.trim();
    match p.t {
        Num => {
            if p.name == "weight" {
                if let Some((_, w)) = WEIGHTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
                    return Ok(Val::N(*w));
                }
            }
            let v = parse_scalar(p, s)?;
            Ok(Val::N(v))
        }
        Vec2 => {
            let l = s.to_ascii_lowercase();
            if p.u == U::Px {
                if let Some((x, y)) = pos_keyword(&l, cx) {
                    return Ok(Val::V(x, y));
                }
            }
            let parts: Vec<&str> = s.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).collect();
            let conv = |part: &str, axis: f64| -> Result<f64> {
                if p.u == U::Px && part.ends_with('%') {
                    let v: f64 = part.trim_end_matches('%').parse().map_err(|_| anyhow!("bad value '{part}' for {}", p.name))?;
                    Ok(v / 100.0 * axis)
                } else {
                    parse_scalar(p, part)
                }
            };
            match parts.len() {
                1 => {
                    let v = conv(parts[0], cx.cw)?;
                    if p.u == U::Px {
                        bail!("'{}' needs x,y (or a keyword like center/top/bottom-left)", p.name)
                    }
                    Ok(Val::V(v, v))
                }
                2 => Ok(Val::V(conv(parts[0], cx.cw)?, conv(parts[1], cx.ch)?)),
                _ => bail!("'{}' expects x,y", p.name),
            }
        }
        Color => Ok(Val::C(super::value::Color::parse(s)?)),
        Str => Ok(Val::S(s.to_string())),
        Bool => Ok(Val::B(match s.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" | "" => true,
            "0" | "false" | "no" | "off" => false,
            _ => bail!("'{}' expects true/false", p.name),
        })),
        Enum(opts) => {
            let l = s.to_ascii_lowercase().replace(['-', '_'], "");
            if let Some(o) = opts.iter().find(|o| o.replace('-', "") == l) {
                Ok(Val::S(o.to_string()))
            } else {
                let hint = suggest(opts.iter().copied(), s).map(|h| format!(" Did you mean '{h}'?")).unwrap_or_default();
                bail!("'{}' must be one of {}.{}", p.name, opts.join("|"), hint)
            }
        }
    }
}

/// Clamps numeric values to the declared range.
pub fn clamp_val(p: &P, v: Val) -> Val {
    match v {
        Val::N(n) if p.t == Num => Val::N(n.clamp(p.min, p.max)),
        other => other,
    }
}

/// Short type/range description used in help output.
pub fn describe(p: &P) -> String {
    let ty = match p.t {
        Num => "num".to_string(),
        Vec2 => "x,y".to_string(),
        Color => "color".to_string(),
        Str => "text".to_string(),
        Bool => "bool".to_string(),
        Enum(o) => o.join("|"),
    };
    let def = match p.d {
        N(n) => fmt_num(n),
        V(x, y) => format!("{},{}", fmt_num(x), fmt_num(y)),
        C(c) => c.to_string(),
        S(s) => {
            if s.is_empty() {
                "''".into()
            } else {
                s.to_string()
            }
        }
        B(b) => b.to_string(),
        Center => "center".into(),
        CompW => "compW".into(),
        CompH => "compH".into(),
    };
    let range = if p.t == Num && p.min.is_finite() && p.max.is_finite() { format!(" {}..{}", fmt_num(p.min), fmt_num(p.max)) } else { String::new() };
    let anim = if p.anim { "" } else { " (static)" };
    format!("{}={} [{}{}]{} {}", p.name, def, ty, range, anim, p.desc)
}

#[cfg(test)]
mod tests {
    use super::*;
    const CX: VCtx = VCtx { cw: 1920.0, ch: 1080.0 };

    #[test]
    fn audio_effect_settings_have_ranges_around_their_defaults() {
        // the mixer draws its sliders from these ranges
        for e in AUDIO_EFFECTS {
            for p in e.params.iter().filter(|p| p.t == Num) {
                assert!(p.min.is_finite() && p.max.is_finite() && p.min < p.max, "{}.{} has no range", e.name, p.name);
                let d = default_val(p, CX).num();
                assert!(d >= p.min && d <= p.max, "{}.{} default {d} is outside {}..{}", e.name, p.name, p.min, p.max);
                assert!(!p.anim, "{}.{} must stay static", e.name, p.name);
            }
        }
    }

    #[test]
    fn parse_values() {
        let op = find(LAYER, "opacity").unwrap();
        assert_eq!(parse_val(op, "50%", CX).unwrap(), Val::N(0.5));
        let sc = find(LAYER, "scale").unwrap();
        assert_eq!(parse_val(sc, "120%", CX).unwrap(), Val::V(1.2, 1.2));
        assert_eq!(parse_val(sc, "1.5,2", CX).unwrap(), Val::V(1.5, 2.0));
        let pos = find(LAYER, "pos").unwrap();
        assert_eq!(parse_val(pos, "center", CX).unwrap(), Val::V(960.0, 540.0));
        assert_eq!(parse_val(pos, "50%,25%", CX).unwrap(), Val::V(960.0, 270.0));
        let vol = find(CLIP, "vol").unwrap();
        assert_eq!(parse_val(vol, "-6dB", CX).unwrap(), Val::N(-6.0));
        let w = find(TEXT, "weight").unwrap();
        assert_eq!(parse_val(w, "black", CX).unwrap(), Val::N(900.0));
        let blend = find(LAYER, "blend").unwrap();
        assert!(parse_val(blend, "scren", CX).unwrap_err().to_string().contains("screen"));
    }

    #[test]
    fn names_and_aliases_are_unique() {
        for (what, names) in [
            ("effect", EFFECTS.iter().flat_map(|e| std::iter::once(e.name).chain(e.alias.iter().copied())).collect::<Vec<_>>()),
            ("audio effect", AUDIO_EFFECTS.iter().flat_map(|e| std::iter::once(e.name).chain(e.alias.iter().copied())).collect()),
            ("transition", TRANSITIONS.iter().flat_map(|t| std::iter::once(t.name).chain(t.alias.iter().copied())).collect()),
        ] {
            let mut seen = std::collections::HashSet::new();
            for n in names {
                assert_eq!(n, n.to_ascii_lowercase().replace(['-', '_'], ""), "{what} name '{n}' must be normalized");
                assert!(seen.insert(n), "{what} name or alias '{n}' is used twice");
            }
        }
        for e in EFFECTS.iter().chain(AUDIO_EFFECTS) {
            let mut seen = std::collections::HashSet::new();
            for p in e.params {
                for n in std::iter::once(p.name).chain(p.alias.iter().copied()) {
                    assert!(seen.insert(n.to_ascii_lowercase()), "{}: param name or alias '{n}' is used twice", e.name);
                }
            }
        }
    }

    #[test]
    fn lookups() {
        assert!(effect("Gaussian-Blur").is_some());
        assert!(effect("greenscreen").is_some());
        assert!(audio_effect("compressor").is_some());
        let (t, extra) = transition("wipeleft").unwrap();
        assert_eq!(t.name, "wipe");
        assert_eq!(extra[0].1, Val::S("left".into()));
        assert_eq!(transition("crossfade").unwrap().0.name, "dissolve");
        assert!(item_prop(ItemKind::Text, "fontsize").is_some());
        assert!(item_prop(ItemKind::Clip, "position").is_some());
    }
}
