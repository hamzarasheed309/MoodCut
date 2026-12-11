//! Model Context Protocol server (JSON-RPC 2.0), transport-agnostic.
//!
//! Token-efficiency design:
//! - 8 small tools; the big reference lives behind `help(topic)`.
//! - `edit` takes a whole MoodCut Script (dozens of edits per call, atomic).
//! - Results are compact diffs/outlines, never full project JSON (unless asked).
//! - `preview` returns one contact-sheet image instead of N frames.

pub mod craft;
pub mod direction;
pub mod docs;
pub mod stdio;

use crate::engine::Engine;
use crate::ops::outline;
use crate::render::encode::{self, RenderOpts};
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub const INSTRUCTIONS: &str = "MoodCut is a local video editor + motion graphics engine. Workflow: media(import) -> view -> edit (send MANY script lines per call; atomic) -> preview (small contact sheet to check) -> render. \
Ids: m# media, c# clips, t# text, g# shapes, s# comps; tracks V1 (bottom) V2.. and A1... Times in seconds. \
Effects and motion graphics are native first: help('vfx') builds what current videos use (glitch and zoom/whip/spin hits, neon/chrome/hologram/glitch type, film/VHS/CRT looks, synthwave, particles, visualizers, shatter, dust) in one line each from layers, effects, comps and keyframes, explains how each is made, and how to combine effects, blend modes, mattes, precomps and audio links into your own; build with those before writing HTML. \
HTML/CSS/JS with the graphic tool is for what layers can't do (web-style layouts, data charts, CSS type systems, three.js scenes): rendered to video with alpha and imported as media; put every text, color and number people may change in a {{name|default}} field so they can edit it in the editor without code. \
For a complete edit from one request follow help('workflow'); run check (with expect) before every render and fix what it reports. \
Direct it like a top creative director: read help('direction') first (brief -> concept -> treatment -> build -> review, design and editing direction, and the ground rules: only commands that exist in help, ids from replies, describe only what a preview or transcript showed, measure before changing, report only what a reply or frame confirmed, say plainly when MoodCut can't do something); help('features') says when to use each feature, how, how to verify it, and when not to. \
Work like a senior editor and motion designer, never generic: read help('style') and the closest help('recipes') before building; set a brand kit (brand <preset> or the client's font/colors), one look, 2-3 reusable motion moves, and sound design (sfx whoosh/hit/riser); check target=reels|tiktok|shorts|youtube flags hooks, pacing, platform safe zones and craft issues. \
AI voice-over (ElevenLabs: cloned or library voices) with the voice tool and AI video generation (Runway, fal.ai, Higgsfield: Gen-4.5, Veo 3.1, Kling, Seedance...) with the video tool, on the person's own API keys: help('voice'), help('video'); clone only with the speaker's permission; video costs them credits, so make what was asked. \
Premiere/After Effects tools and panels (rolling edits, lift/extract, paste attributes, align, keyframe assistant, cameras, Lumetri, scopes, Essential Sound) are script commands: help('tools'). \
After Effects work is native too: compositions and precomps with Collapse Transformations, time remap, reverse and freeze, and Essential Properties that turn one precomp into a template (comp expose; help('layers')), layer comps with the layer stack and switches, 3D layers with lights, shadows, materials, extrusion, camera rigs and depth of field (help('3d')), particles, simulations (shatter, card dance, caustics, wave world), liquify and mesh warps, audio-reactive graphics (audiokeys, audiospectrum), range-selector text animators, shape path operators and 260 video effects including effects that read other layers as maps (help('mograph'), help('effects')), expression links (link / expr), the Warp Stabilizer (stabilize <clip>; help('tracking')), and cleanup (contentfill, rotobrush, wireremoval). \
The edit tool description has a cheat sheet; call help(topic) for full references (edit, tools, layers, vfx, mograph, effects, transitions, anim, 3d, text, templates, macros, graphics, color, scopes, render).";

pub struct Mcp {
    pub eng: Result<Arc<Engine>, String>,
}

fn text_result(s: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": s.into()}]})
}

fn err_result(s: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": s.into()}], "isError": true})
}

pub fn tools() -> Value {
    json!([
        {
            "name": "project",
            "description": "Create/open/save a MoodCut project, undo/redo. action: new | open | save | info | undo | redo | history | recover. new takes name, size (1920x1080, 9:16, 4k...), fps, optional path (.mcut). save with path = Save As. A .mcut keeps everything (media, every comp, track, clip, effect, keyframe, mask, transition, text, marker, mix and the brand kit) and autosaves after every edit; open reports media it relinked or couldn't find and anything it repaired. recover lists untitled projects autosaved before a crash or never saved; recover path=<file> brings one back.",
            "inputSchema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["new", "open", "save", "info", "undo", "redo", "history", "recover"]},
                "path": {"type": "string"}, "name": {"type": "string"}, "size": {"type": "string"}, "fps": {"type": "number"}, "n": {"type": "integer"}
            }, "required": ["action"]},
            "annotations": {"title": "Project", "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "media",
            "description": "The media library (scales to thousands of files). action:\n\
import: paths = files, folders (recursive by default), globs (D:/shoot/**/*.mp4) or http(s) URLs; tag='day1' tags them. Unreadable files are skipped and reported.\n\
list: compact lines, filters kind (video|audio|image|graphic|still) q (words in name/path/note/tags) tag min_dur max_dur orientation (landscape|portrait|square) used (bool), sort (name|dur|date|size|path), offset/limit paging, detail=2 adds paths.\n\
find: browse a disk folder without importing (path, pattern, recursive, files=true lists names).\n\
proxy: preview proxies (small fast copies of 4K/HEVC footage, built in the background; exports always use the originals): ids=m1..m9|all to build, op=delete|cancel, mode=auto|all|off for new imports, enabled=false to preview the originals. No ids = status.\n\
Organise with edit lines: tag m1..m40 broll | note m3 'drone over beach at sunset' | untag | relink m3 <path> | unimport m5. See footage with preview media=...",
            "inputSchema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["import", "list", "find", "proxy"]},
                "ids": {"type": "string"}, "op": {"type": "string"}, "mode": {"type": "string"}, "enabled": {"type": "boolean"},
                "paths": {"type": "array", "items": {"type": "string"}}, "recursive": {"type": "boolean"}, "tag": {"type": "string"},
                "kind": {"type": "string"}, "q": {"type": "string"}, "min_dur": {"type": "number"}, "max_dur": {"type": "number"},
                "orientation": {"type": "string"}, "used": {"type": "boolean"}, "sort": {"type": "string"},
                "offset": {"type": "integer"}, "limit": {"type": "integer"}, "detail": {"type": "integer"},
                "path": {"type": "string"}, "pattern": {"type": "string"}, "files": {"type": "boolean"}
            }, "required": ["action"]},
            "annotations": {"title": "Media library", "destructiveHint": false, "openWorldHint": true}
        },
        {
            "name": "edit",
            "description": "Apply a MoodCut Script: one command per line, all-or-nothing. Returns a diff (+created ~changed -removed !warning).\n\
Place: add <m|path>[in-out] [V2] [at=T] [dur=] [props] | append m1[0-5] m2 | text 'Hi' at=0 dur=3 size=120 enter=fadeUp exit=fadeDown | shape rect w=400 h=80 fill=#f05 | solid #000 | adjust\n\
Edit: cut <id|V1> at=T | trim <id> start=+1 end=-0.5 | del <ids> [ripple] | move <id> at=T [track=V2] | speed <id> 2x | freeze <id> at=T | dup <id>\n\
Props: set <id> pos=center scale=1.2 rot=10 opacity=50% blend=screen vol=-6dB | kf <id> scale 0:1 2:1.2@outBack | expr <id> pos 'wiggle(2,20)'\n\
Look: fx <id> blur radius=8 | fx c1.f1 radius=4|off|del | color <id> cinematic | color <id> exposure=.3 temp=-10 mask=m1 mix=.75 | fx <id> curves master='0,0 .3,.25 .7,.8 1,1' mask=m1 | lut <id> file='C:/LUTs/look.cube' amount=.8 mask=m1 | tr <a> <b> dissolve 0.5 | tr V1 dissolve | fade <id> in=0.5 out=1 | mask <id> ellipse feather=40 | mask c1 path d='M0.1,0.1 C0.2,0.05 0.4,0.05 0.5,0.1 L0.8,0.7 Z' feather=8 | kf c1.m1 d 0:M0,0C0.2,0.1,0.3,0.1,0.5,0 1:M0,0C0.2,0.2,0.3,0.2,0.5,0 | anim <id> popIn,fadeOut\n\
Sound: afx <clip|A1|master> eq bass=3 | afx A1.a1 off|del|ratio=4 | sound <clip> dialogue | sfx whoosh at=2 | duck A2 by=A1 | master lufs=-14 limiter=1 | kf c1 vol 0:-60 1:0\n\
Pro: title lowerthird text='Jane' sub='CEO' | captions <clip> | autocut silence <clip> | montage m1,m2 music=m3 beats=2 | reframe 9:16 | duck A1 by=A2 | parent <a> <b> | precomp <ids>\n\
Tools (help tools): roll <id> +0.3 | lift|extract 2 5 | swap a b | paste <from> <to> fx | stagger <ids> by=0.1 | align <ids> center | ease <id> all easy | kf <id> all reverse | null | camera move=pushin layers=V2 | sound <clip> dialogue | workarea 2 8\n\
Finish (help style, sfx, brand): brand bold | sfx whoosh on=transitions | sfx hit at=0.1 | speedramp V1 at=3 to=4x | punchin V1 | jcut c4 by=0.4 | captions V1 style=punch | anim t1 slamIn|wipeInLeft|whipInRight\n\
Masks/track (help masks, tracking): mask c1 ellipse window | mask c1.m1 pt 3 .4,.3 at=2 | fx c1 blur mask=m1*-m2 | track c1.m1 mode=perspective | track c1 corners='..' to=cornerpin on=c5 | camtrack c1 -> preview view=points id=c1 -> camtrack c1 attach text 'Hi' at=p3,p7,p9 | stabilize c1 smooth=50 (Warp Stabilizer)\n\
After Effects (help layers, 3d, mograph): comp new 'M' 1920x1080 30 layers | layer <ids> up|down|front|back|to=1 | layer <id> solo=1 lock=1 preserve=1 effects=0 | text 'GO' 3d=1 extrude=50 castShadows=on | light rig=studio | camera move=orbit amount=25 | set <cam> dof=1 focus=1800 | fx <id> particles|lightsweep|lightning|beam|puppet|sphere|pageturn | anim t1 rangeIn|decode | shape star pucker=-40 twist=90 | link t2 rot to=l1.rot\n\
VFX, no HTML (help vfx): vfx glitch|zoom|whip|spin|flash|leak at=<cut> | vfx neon|chrome|hologram|glitchtext|scribble text='GO' | vfx film|vhs|crt|noir [layers] | vfx shatter|disintegrate|ink <layer> | vfx retrogrid|meshgradient|embers|hyperspace | vfx visualizer layer=<music> logo=<layer> | audiokeys <music> bands=3\n\
Comps (help layers): precomp <ids> [full] | precomp <clip> leave | set <precomp> collapse=1 reverse=1 hold=1 fps=12 | comp expose s2 t1.text as=Title -> set c9 Title='Hi' | comp list | comp tree | comp open c9\n\
Grade, Resolve style (help grade): color c1 input=slog3 wb=auto | node c1 add | node c1 1 primaries gainR=1.03 gammaY=.02 | node c1 add parallel | node c1 2 qualify hsl hue=25 | node c1 2 huecurves hueSat='.07,-.2' | grade save look from=c1 | match c2..c9 to=c1\n\
Mix (help mix): bus add B1 name=Dialogue | track set A1 out=B1 | send A1 B2 -12dB | kf A1 vol 0:-6 4:0 | afx B1 rack=podcast-voice | repair A1 | roomtone A1\n\
Selectors: sel (editor selection) after:T at:T kind:text V2:after:5; time playhead. Scopes: preview scope=waveform|vectorscope|all|spectrum|mix.\n\
Refs: $ = last created item, $2 = 2nd created in this script. Times: 12.5, 1:02, 90f, end, c3.end+0.5, @marker. undo / redo alone. help('edit') lists everything.",
            "inputSchema": {"type": "object", "properties": {"script": {"type": "string", "description": "MoodCut Script lines"}}, "required": ["script"]},
            "annotations": {"title": "Edit timeline", "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        },
        {
            "name": "view",
            "description": "Read state as compact text. what: timeline (default; detail 0 summary, 1 items, 2 all props) | item (id) | media | comps | markers | transcript (id) | search (q: words in media names/notes/tags and every analyzed transcript, with times) | history | log | json (id or comp).",
            "inputSchema": {"type": "object", "properties": {
                "what": {"type": "string", "enum": ["timeline", "item", "media", "comps", "markers", "transcript", "search", "history", "log", "json", "mix", "grade"]},
                "id": {"type": "string"}, "detail": {"type": "integer", "minimum": 0, "maximum": 2}, "comp": {"type": "string"},
                "q": {"type": "string"}, "limit": {"type": "integer"}
            }},
            "annotations": {"title": "View", "readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "preview",
            "description": "Look at the edit or the footage. Timeline: t=seconds for one frame, or n=frames for a labeled contact sheet across range (default whole comp). Footage: media=m1..m48 | all | tag:broll | kind:video gives poster frames labeled id+length (48 per sheet, offset pages); media=m5 n=8 [range=a-b] gives a filmstrip of that file with source times (pick in/out points). Scopes: scope=waveform|parade|vectorscope|histogram|falsecolor|all at t gives the scope plus measured levels, clipping and color cast (grade by numbers); region=cx,cy,w,h scopes a patch (skin, sky). ref=<still> split=0.5 shows a saved still beside the frame. Masks: view=matte|overlay id=c1.m1 (or c1.m1*m2) shows the matte as gray, or outlines with numbered path vertices for `mask c1.m1 pt N x,y`. 3D camera track: view=points id=c1 shows the solved track points numbered (p12) through the solved camera, to pick points for `camtrack c1 ground=` and `camtrack c1 attach`. pick=x,y (0-1 or px) reads RGB/HSL/luma of a 5x5 patch. Small widths save tokens.",
            "inputSchema": {"type": "object", "properties": {
                "t": {"type": "number"}, "times": {"type": "array", "items": {"type": "number"}}, "n": {"type": "integer", "minimum": 1, "maximum": 24},
                "range": {"type": "string", "description": "a-b seconds"}, "width": {"type": "integer"}, "comp": {"type": "string"},
                "media": {"type": "string"}, "offset": {"type": "integer"},
                "scope": {"type": "string", "enum": ["waveform", "parade", "vectorscope", "histogram", "falsecolor", "all", "spectrum", "spectrogram", "loudness", "phase", "mix"]},
                "view": {"type": "string", "enum": ["matte", "overlay", "points"]}, "id": {"type": "string"}, "pick": {"type": "string"},
                "region": {"type": "string"}, "ref": {"type": "string"}, "split": {"type": "number"}, "target": {"type": "string"}
            }},
            "annotations": {"title": "Preview frames", "readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "analyze",
            "description": "Analyze media or a clip's media (cached): silence (thresh,min) | scenes (thresh) | loudness | beats | transcript (lang, model, src=.srt) | black | stats (exposure hints). target can be many: m1..m40, all, tag:interviews, kind:video (runs in parallel, one line each).",
            "inputSchema": {"type": "object", "properties": {
                "target": {"type": "string"}, "kind": {"type": "string", "enum": ["silence", "scenes", "loudness", "beats", "transcript", "black", "stats", "noise", "spectrum", "dynamics"]},
                "params": {"type": "object", "additionalProperties": {"type": ["string", "number"]}}
            }, "required": ["target", "kind"]},
            "annotations": {"title": "Analyze", "readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "render",
            "description": "Export. action: start (default) | status | list | cancel. preset: mp4 youtube social draft hevc av1 prores prores4444 webm webm-alpha mov-alpha gif png mp3 wav; deliverables without encoding: srt vtt (captions), chapters (YouTube, from markers), xml (Premiere Pro / Resolve timeline), edl, stems (a WAV per bus plus the mix, each with measured loudness). Options: out, range a-b or work (the work area), scale, hw (auto, the default: the best GPU's encoder; off: CPU encoding; nvenc | qsv | amf), wait=true to block until done.",
            "inputSchema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["start", "status", "list", "cancel"]},
                "preset": {"type": "string"}, "out": {"type": "string"}, "range": {"type": "string"}, "scale": {"type": "number"},
                "hw": {"type": "string"}, "comp": {"type": "string"}, "id": {"type": "string"}, "wait": {"type": "boolean"}
            }},
            "annotations": {"title": "Render", "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "graphic",
            "description": "Design motion graphics as HTML/CSS/JS (like a web page or artifact) and import them as media. CSS animations/transitions, Web Animations, GSAP/anime.js/Lottie, canvas and SVG render frame-accurately in a headless browser, transparent by default. Returns the media id, its editable fields, layout checks, JS errors and a contact sheet.\n\
html: full page or body fragment (Inter built in; library media as src='mc://m3'; window.MC = {duration,fps,width,height,vars}). FIELDS: people edit graphics in the editor without code, so every visible text, color and number that may change is a {{name|default}} placeholder (<h1>{{title|Big launch}}</h1>, background:{{accent|var(--brand-accent)}}); the type follows the default; time outros from var(--mc-dur). Optional: name, dur (s; 0 = still, captured at `at` s; default 5), size (default comp), fps, alpha (default true), vars (field values; null resets one), place ('V3 at=2' also adds a clip), id (re-render that graphic in place: new html, or just vars), from (new variant, e.g. other vars), replace (clip id to point at the result), editable (default true: html without fields gets its texts and colors made into fields), preview (frames in sheet, default 6). id + source=true returns the current html and fields without rendering (people may have edited them); refresh=true re-renders every graphic rendered with an older brand kit. help('graphics') for patterns.",
            "inputSchema": {"type": "object", "properties": {
                "html": {"type": "string"}, "name": {"type": "string"}, "dur": {"type": "number"}, "size": {"type": "string"}, "fps": {"type": "number"},
                "alpha": {"type": "boolean"}, "vars": {"type": "object", "additionalProperties": {"type": ["string", "number", "boolean", "null"]}},
                "place": {"type": "string"}, "id": {"type": "string"}, "from": {"type": "string"}, "replace": {"type": "string"}, "preview": {"type": "integer", "minimum": 0, "maximum": 12},
                "at": {"type": "number", "description": "stills: animation time to capture (s)"},
                "editable": {"type": "boolean"}, "source": {"type": "boolean"}, "refresh": {"type": ["boolean", "array"], "items": {"type": "string"}}
            }},
            "annotations": {"title": "HTML motion graphic", "destructiveHint": false, "openWorldHint": true}
        },
        {
            "name": "check",
            "description": "Quality-check the edit before rendering (and after big changes). Finds black gaps, 1-2 frame gaps, flash frames, layers hidden under opaque clips, offline media, upscaled/soft footage, fps judder, transitions without handles, text/graphics outside title-safe, off-screen or overlapping, small or low-contrast text, text too short to read, fast captions, audio past the picture, music under dialogue without ducking, and the real mix loudness/true peak vs the delivery target. Each problem has an id/time and usually a fix line; fix=true applies them as one undoable edit. Craft notes (C#: weak hook, slow pacing, static shots, linear easing, too many transition types, silent transitions/titles, inconsistent type, missing brand or captions) come with `try:` commands that are never auto-applied: act on them as an editor would. expect verifies the request: {dur, dur_tol, size:'1080x1920', aspect, fps, lufs, captions, music, max_shot, min_shot}. target: web (default, -14 LUFS) | reels | tiktok | shorts (vertical UI zones, hook, pacing) | youtube | social | podcast (-16) | broadcast (-23). Returns frames of visual problems with title-safe guides (and the app UI zones for short-form).",
            "inputSchema": {"type": "object", "properties": {
                "comp": {"type": "string"}, "target": {"type": "string"}, "fix": {"type": "boolean"}, "audio": {"type": "boolean"}, "frames": {"type": "boolean"},
                "safe": {"type": "number", "description": "title-safe margin fraction, default 0.05"},
                "expect": {"type": "object", "properties": {
                    "dur": {"type": "number"}, "dur_tol": {"type": "number"}, "size": {"type": "string"}, "aspect": {"type": "string"}, "fps": {"type": "number"},
                    "lufs": {"type": "number"}, "captions": {"type": "boolean"}, "music": {"type": "boolean"}, "max_shot": {"type": "number"}, "min_shot": {"type": "number"}
                }}
            }},
            "annotations": {"title": "Check edit quality", "readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "voice",
            "description": "AI voice-over through ElevenLabs (the person's API key): their cloned voices and ElevenLabs' voice library, speech in 70+ languages, imported as media (tag voice, the script as its note) and optionally placed on the timeline. help('voice') has the details. action:\n\
status: connection, plan and characters left, voices (id, name, traits) and recent tasks. Start here; search=<words> or which=mine|library narrows the list.\n\
speak: voice=<id|name> text='...' (a blank line starts a new clip) [model=eleven_v4|eleven_v4_turbo|eleven_v3|eleven_multilingual_v2|eleven_flash_v2_5] [language=English] [stability=0-1 (low = expressive)] [similarity=0-1] [style=0-1] [speed=0.7-1.2] [takes=1-3] [seed=N repeats a take] [at=seconds|playhead to also place it] -> media ids (and clip ids). Loudness is evened out to -16 LUFS (loudness=false keeps it).\n\
clone: name='Narrator' media=m3 (or path=...) [start= end= seconds; default up to 2 minutes] [denoise=true for noisy recordings] consent=true. ONLY when the person confirms it is their voice or the speaker agreed: ask first. Needs a paid ElevenLabs plan.\n\
models | rename: voice= name= | delete: voice= (their own voices only) | wait: id= | retry: id= | cancel [id=].\n\
speak/clone wait until done (wait=false returns at once). Not connected: ask the person to add their ElevenLabs key in the editor (Edit > AI Services); never ask for the key in chat. Errors say what to do.",
            "inputSchema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["status", "voices", "models", "speak", "clone", "wait", "retry", "rename", "delete", "cancel"]},
                "voice": {"type": "string"}, "text": {"type": "string"}, "model": {"type": "string"}, "language": {"type": "string"},
                "stability": {"type": "number", "minimum": 0, "maximum": 1}, "similarity": {"type": "number", "minimum": 0, "maximum": 1}, "style": {"type": "number", "minimum": 0, "maximum": 1},
                "speed": {"type": "number", "minimum": 0.7, "maximum": 1.2}, "boost": {"type": "boolean"},
                "takes": {"type": "integer", "minimum": 1, "maximum": 3}, "seed": {"type": "integer"},
                "split": {"type": "boolean"}, "at": {"type": ["number", "string"]}, "numbers": {"type": "boolean"}, "loudness": {"type": ["number", "boolean"]},
                "name": {"type": "string"}, "media": {"type": "string"}, "path": {"type": "string"}, "start": {"type": "number"}, "end": {"type": "number"},
                "denoise": {"type": "boolean"}, "description": {"type": "string"}, "consent": {"type": "boolean"},
                "search": {"type": "string"}, "which": {"type": "string", "enum": ["all", "mine", "library"]}, "refresh": {"type": "boolean"},
                "wait": {"type": "boolean"}, "id": {"type": "integer"}
            }, "required": ["action"]},
            "annotations": {"title": "AI voice", "destructiveHint": false, "openWorldHint": true}
        },
        {
            "name": "video",
            "description": "AI video generation through Runway (Gen-4.5, Veo 3.1, Kling 3/4, Seedance 2.5, Gemini Omni) fal.ai (Veo 3.1, Kling, Seedance, Hailuo, Wan, any fal endpoint) and Higgsfield (Cinema Studio 4, Kling 3.0, Seedance 2.5, Hailuo 3) with the person's API keys. The clip is downloaded, imported (tag ai-video, the prompt as its note) and optionally placed. help('video') has prompting advice. action:\n\
status: connected services, credits, jobs with progress. models: every model with its durations, sizes, sound and frame options.\n\
generate: prompt='subject, action, setting, camera move, lens, light, mood, sound' [model=runway/gen4.5|runway/veo3.1|fal/kling-v3-pro|...] [duration=seconds] [aspect=16:9|9:16|1:1] [resolution=720p|1080p|4k] [audio=true|false] [negative='...'] [seed=N] [image=frame (the Program monitor at the playhead or image_t=) | m3 (a still, or a video frame at image_t=) | path] [end_image=... the same, for models with a last frame] [at=seconds|playhead [track=V2]] [params={...} extra provider fields] [endpoint=owner/app/path with model=fal/custom].\n\
Video takes 1-5 minutes: generate waits up to 4 minutes, then returns the job id: wait id=<n> waits again. retry id= | cancel [id=] (also stops it at the provider).\n\
It costs the person credits: generate only what they asked for, one take at a time unless they want variations. Not connected: ask them to add a key in the editor (Edit > AI Services); never ask for a key in chat.",
            "inputSchema": {"type": "object", "properties": {
                "action": {"type": "string", "enum": ["status", "models", "generate", "wait", "retry", "cancel"]},
                "prompt": {"type": "string"}, "model": {"type": "string"}, "provider": {"type": "string", "enum": ["runway", "fal", "higgsfield"]},
                "duration": {"type": "number"}, "aspect": {"type": "string"}, "resolution": {"type": "string"}, "audio": {"type": "boolean"},
                "negative": {"type": "string"}, "seed": {"type": "integer"},
                "image": {"type": "string"}, "image_t": {"type": "number"}, "end_image": {"type": "string"}, "end_image_t": {"type": "number"},
                "at": {"type": ["number", "string"]}, "track": {"type": "string"}, "params": {"type": "object"}, "endpoint": {"type": "string"},
                "wait": {"type": "boolean"}, "id": {"type": "integer"}
            }, "required": ["action"]},
            "annotations": {"title": "AI video", "destructiveHint": false, "openWorldHint": true}
        },
        {
            "name": "help",
            "description": "MoodCut reference on demand. Start with direction (creative direction and the no-guessing rules) and features (when and how to use each feature). topic: workflow direction features style recipes platforms sfx brand voice video edit tools masks tracking grade mix time props effects audio transitions anim 3d text shapes templates macros color scopes expr render analyze graphics examples fonts.",
            "inputSchema": {"type": "object", "properties": {"topic": {"type": "string"}}},
            "annotations": {"title": "Help", "readOnlyHint": true, "openWorldHint": false}
        }
    ])
}

fn s(v: &Value, k: &str) -> Option<String> {
    match &v[k] {
        Value::String(x) => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl Mcp {
    pub fn new(eng: Result<Arc<Engine>, String>) -> Mcp {
        Mcp { eng }
    }

    /// Handles one JSON-RPC message. Returns None for notifications.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        if let Value::Array(batch) = msg {
            let out: Vec<Value> = batch.iter().filter_map(|m| self.handle(m)).collect();
            return if out.is_empty() { None } else { Some(Value::Array(out)) };
        }
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let id = id?;
        if method.is_empty() {
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": "invalid request"}}));
        }
        let result = match method {
            "initialize" => {
                let want = params["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSIONS[0]);
                let ver = if PROTOCOL_VERSIONS.contains(&want) { want } else { PROTOCOL_VERSIONS[0] };
                Ok(json!({
                    "protocolVersion": ver,
                    "capabilities": {"tools": {"listChanged": false}, "prompts": {"listChanged": false}},
                    "serverInfo": {"name": "moodcut", "title": "MoodCut Video Editor", "version": crate::VERSION},
                    "instructions": INSTRUCTIONS
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                // a bug in one tool must never take the connection down with it
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.call(name, &args))) {
                    Ok(r) => Ok(r),
                    Err(e) => {
                        let why = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
                        Ok(err_result(format!("MoodCut hit an internal error in {name} ({why}); nothing was changed. Please report it; you can carry on.")))
                    }
                }
            }
            "resources/list" => Ok(json!({"resources": []})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "prompts/list" => Ok(json!({"prompts": prompts().iter().map(|p| json!({"name": p.name, "title": p.title, "description": p.desc, "arguments": p.args.iter().map(|(n, d, r)| json!({"name": n, "description": d, "required": r})).collect::<Vec<_>>()})).collect::<Vec<_>>()})),
            "prompts/get" => {
                let name = params["name"].as_str().unwrap_or("");
                match prompts().into_iter().find(|p| p.name == name) {
                    Some(p) => {
                        let args = params["arguments"].as_object().cloned().unwrap_or_default();
                        let get = |k: &str| args.get(k).and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                        let missing: Vec<&str> = p.args.iter().filter(|(n, _, r)| *r && get(n).is_none()).map(|(n, ..)| *n).collect();
                        if missing.is_empty() {
                            Ok(json!({"description": p.desc, "messages": [{"role": "user", "content": {"type": "text", "text": (p.build)(&get)}}]}))
                        } else {
                            Err((-32602, format!("missing argument(s): {}", missing.join(", "))))
                        }
                    }
                    None => Err((-32602, format!("unknown prompt '{name}'"))),
                }
            }
            "logging/setLevel" => Ok(json!({})),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
        })
    }

    pub fn call(&self, name: &str, a: &Value) -> Value {
        if name == "help" {
            return text_result(docs::help(&s(a, "topic").unwrap_or_default()));
        }
        let eng = match &self.eng {
            Ok(e) => e.clone(),
            Err(e) => return err_result(format!("MoodCut can't start: {e}")),
        };
        let r = match name {
            "project" => self.t_project(&eng, a),
            "media" => self.t_media(&eng, a),
            "edit" => self.t_edit(&eng, a),
            "view" => self.t_view(&eng, a),
            "preview" => return self.t_preview(&eng, a),
            "graphic" => return self.t_graphic(&eng, a),
            "check" | "qa" | "review" => return self.t_check(&eng, a),
            "analyze" => self.t_analyze(&eng, a),
            "render" => self.t_render(&eng, a),
            "voice" | "tts" => crate::ai::voice::mcp_tool(&eng, a),
            "video" | "genvideo" => crate::ai::video::mcp_tool(&eng, a),
            other => Err(anyhow::anyhow!("unknown tool '{other}'")),
        };
        match r {
            Ok(t) => text_result(t),
            Err(e) => err_result(format!("{e:#}")),
        }
    }

    fn t_project(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let action = s(a, "action").unwrap_or_else(|| "info".into());
        match action.as_str() {
            "new" => {
                let name = s(a, "name").unwrap_or_else(|| "Untitled".into());
                let (w, h) = s(a, "size").and_then(|x| crate::ops::exec::parse_size(&x)).unwrap_or((1920, 1080));
                let fps = a["fps"].as_f64().unwrap_or(30.0);
                let path = s(a, "path").map(|p| {
                    let mut pb = std::path::PathBuf::from(p);
                    if pb.extension().is_none() {
                        pb.set_extension("mcut");
                    }
                    pb
                });
                eng.new_project(&name, w, h, fps, path)
            }
            "open" => eng.open(&s(a, "path").ok_or_else(|| anyhow::anyhow!("open needs path"))?),
            "save" => eng.save(s(a, "path").as_deref()),
            "recover" => match s(a, "path") {
                Some(p) => eng.recover(&p),
                None => {
                    let list = eng.unsaved();
                    if list.is_empty() {
                        return Ok("no unsaved projects to recover".into());
                    }
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    let lines: Vec<String> = list
                        .iter()
                        .map(|u| {
                            let ago = now.saturating_sub(u.modified);
                            let when = if ago < 3600 { format!("{} min ago", ago / 60) } else if ago < 172_800 { format!("{} h ago", ago / 3600) } else { format!("{} days ago", ago / 86400) };
                            format!("'{}' ({} clips, {} media, {when}): {}", u.name, u.items, u.media, u.path)
                        })
                        .collect();
                    Ok(format!("unsaved projects (recover path=<file>):\n{}", lines.join("\n")))
                }
            },
            "undo" => Ok(eng.undo(a["n"].as_u64().unwrap_or(1) as usize, "mcp")?.log.join("\n")),
            "redo" => Ok(eng.redo(a["n"].as_u64().unwrap_or(1) as usize, "mcp")?.log.join("\n")),
            "history" => {
                let h = eng.history();
                Ok(if h.is_empty() { "no history".into() } else { h.join("\n") })
            }
            _ => {
                let (p, rev, active, path) = eng.snapshot();
                let mut out = outline::project_summary(&p, path.as_ref().map(|x| x.to_string_lossy().to_string()).as_deref(), &active, rev);
                out.push('\n');
                out.push_str(&outline::media_list(&p, 1));
                Ok(out)
            }
        }
    }

    fn t_media(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let action = s(a, "action").unwrap_or_else(|| "list".into());
        let paths: Vec<String> = match &a["paths"] {
            Value::Array(v) => v.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
            Value::String(x) => vec![x.clone()],
            _ => s(a, "path").into_iter().collect(),
        };
        match action.as_str() {
            "import" => {
                if paths.is_empty() {
                    anyhow::bail!("import needs paths");
                }
                for p in paths.iter().filter(|p| !p.starts_with("http")) {
                    eng.check_path(p)?;
                }
                let tags: Vec<String> = s(a, "tag").map(|t| t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
                let out = eng.import_with(&paths, a["recursive"].as_bool().unwrap_or(true), &tags, "mcp")?;
                Ok(out.log.join("\n"))
            }
            "proxy" | "proxies" => {
                use crate::render::proxy::Mode;
                let mut notes = vec![];
                // check everything first, so a bad call changes nothing
                let op = s(a, "op").map(|o| o.to_ascii_lowercase());
                let ids_given = s(a, "ids").or_else(|| s(a, "q")).is_some();
                if let Some(o) = op.as_deref() {
                    if !matches!(o, "create" | "make" | "build" | "delete" | "del" | "remove" | "cancel" | "stop") {
                        anyhow::bail!("unknown op '{o}' (create, delete, cancel)");
                    }
                    if matches!(o, "delete" | "del" | "remove") && !ids_given {
                        anyhow::bail!("op=delete needs ids (e.g. ids=m3 or ids=all)");
                    }
                }
                let mode = match s(a, "mode") {
                    Some(m) => Some(Mode::parse(&m).ok_or_else(|| anyhow::anyhow!("mode must be auto, all or off"))?),
                    None => None,
                };
                if let Some(mode) = mode {
                    eng.proxies.set_mode(mode);
                    notes.push(format!("new imports: {}", match mode { Mode::Off => "no proxies", Mode::Auto => "proxies for heavy footage", Mode::All => "proxies for every video" }));
                }
                if let Some(on) = a["enabled"].as_bool() {
                    eng.proxies.set_enabled(on);
                    notes.push(format!("previews use {}", if on { "proxies where ready" } else { "the original files" }));
                }
                let (p, ..) = eng.snapshot();
                if matches!(op.as_deref(), Some("cancel" | "stop")) {
                    eng.proxies.cancel_all();
                    notes.push("stopped making proxies (the queue is empty)".into());
                } else if let Some(spec) = s(a, "ids").or_else(|| s(a, "q")) {
                    let ids = crate::library::select_media(&p, &spec)?;
                    let ms: Vec<crate::model::project::Media> = ids.iter().filter_map(|i| p.media(i).cloned()).collect();
                    if matches!(op.as_deref(), Some("delete" | "del" | "remove")) {
                        notes.push(format!("deleted {} prox(ies)", eng.proxies.delete(&ms)));
                    } else {
                        let n = eng.proxies.request(&ms, true);
                        let skipped = ms.iter().filter(|m| !crate::render::proxy::eligible(m)).count();
                        notes.push(format!("queued {n} prox(ies){}", if skipped > 0 { format!(" ({skipped} skipped: not video, or with transparency)") } else { String::new() }));
                    }
                }
                notes.push(eng.proxies.summary(&p.media));
                Ok(notes.join("\n"))
            }
            "find" | "browse" | "scan" => {
                let root = paths.first().cloned().ok_or_else(|| anyhow::anyhow!("find needs path (a folder)"))?;
                eng.find_files(&root, s(a, "pattern").as_deref(), a["recursive"].as_bool().unwrap_or(true), a["files"].as_bool().unwrap_or(false), a["limit"].as_u64().unwrap_or(200) as usize)
            }
            _ => {
                let f = crate::library::filter_from_json(a);
                let limit = a["limit"].as_u64().unwrap_or(80).clamp(1, 1000) as usize;
                Ok(eng.media_listing(&f, &s(a, "sort").unwrap_or_default(), a["offset"].as_u64().unwrap_or(0) as usize, limit, a["detail"].as_u64().unwrap_or(1) as u8))
            }
        }
    }

    fn t_edit(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let script = s(a, "script").ok_or_else(|| anyhow::anyhow!("edit needs script"))?;
        let out = eng.edit(&script, "mcp")?;
        let (p, _, active, _) = eng.snapshot();
        let dur = p.comp(&active).map(|c| c.duration()).unwrap_or(0.0);
        let mut s = format!("ok rev {} ({} op{})", out.rev, out.ops, if out.ops == 1 { "" } else { "s" });
        for l in out.log.iter().take(120) {
            s.push('\n');
            s.push_str(l);
        }
        if out.log.len() > 120 {
            s.push_str(&format!("\n… {} more lines", out.log.len() - 120));
        }
        s.push_str(&format!("\n{} dur={}s", active, crate::model::time::fmt_t(dur)));
        Ok(s)
    }

    fn t_view(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let (p, rev, active, _) = eng.snapshot();
        let what = s(a, "what").unwrap_or_else(|| "timeline".into());
        let detail = a["detail"].as_u64().unwrap_or(1).min(2) as u8;
        let comp = s(a, "comp").unwrap_or(active.clone());
        Ok(match what.as_str() {
            "timeline" => {
                let ui = eng.ui();
                let mut head = format!("rev {rev}");
                if let Some(t) = ui.playhead {
                    head.push_str(&format!(" | editor: playhead={}", crate::model::time::fmt_t(t)));
                    if !ui.selection.is_empty() {
                        head.push_str(&format!(" selected={} (script: sel)", ui.selection.join(",")));
                    }
                }
                format!("{head}\n{}", outline::timeline(&p, &comp, &active, detail))
            }
            "item" => {
                let id = s(a, "id").ok_or_else(|| anyhow::anyhow!("view item needs id"))?;
                if let Some(c) = p.comp(&id) {
                    outline::timeline(&p, &c.id, &active, detail.max(1))
                } else {
                    let it = p.item(&id).ok_or_else(|| anyhow::anyhow!("unknown item {id}"))?;
                    outline::item_detail(&p, it)
                }
            }
            "media" => eng.media_listing(&Default::default(), "", 0, 200, detail.max(1)),
            "search" | "find" => {
                let q = s(a, "q").or_else(|| s(a, "id")).ok_or_else(|| anyhow::anyhow!("view search needs q"))?;
                eng.search(&q, a["limit"].as_u64().unwrap_or(40).clamp(1, 500) as usize)
            }
            "comps" => outline::comps_list(&p, &active),
            "markers" => {
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                if c.markers.is_empty() {
                    "no markers".into()
                } else {
                    c.markers.iter().map(|m| format!("{} {}", crate::model::time::fmt_t(m.t), m.name)).collect::<Vec<_>>().join("\n")
                }
            }
            "transcript" => {
                let id = s(a, "id").ok_or_else(|| anyhow::anyhow!("view transcript needs a media or clip id"))?;
                let (_, v) = eng.analyze(&id, "transcript", &BTreeMap::new())?;
                crate::analyze::summarize("transcript", &v, 400)
            }
            "history" => {
                let h = eng.history();
                if h.is_empty() {
                    "no history".into()
                } else {
                    h.join("\n")
                }
            }
            "log" => {
                let l = eng.log.lock();
                l.iter().rev().take(20).map(|e| format!("[{} {}{}] {}", e.rev, e.source, if e.ok { "" } else { " ERR" }, e.script.lines().next().unwrap_or(""))).collect::<Vec<_>>().join("\n")
            }
            "mix" => crate::mcp::docs::mix_view(&p, &comp, eng.mix_report(Some(&comp), None).ok()),
            "grade" => crate::mcp::docs::grade_view(&p, s(a, "id").as_deref()),
            "json" => {
                let id = s(a, "id").unwrap_or(comp.clone());
                if let Some(it) = p.item(&id) {
                    serde_json::to_string(it)?
                } else if let Some(c) = p.comp(&id) {
                    serde_json::to_string(c)?
                } else {
                    anyhow::bail!("unknown id {id}")
                }
            }
            other => anyhow::bail!("unknown view '{other}'"),
        })
    }

    fn t_preview(&self, eng: &Arc<Engine>, a: &Value) -> Value {
        if let Some(pk) = s(a, "pick") {
            let r = (|| -> anyhow::Result<String> {
                let (p, _, active, _) = eng.snapshot();
                let comp = s(a, "comp").unwrap_or(active);
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                let t = a["t"].as_f64().or(eng.ui().playhead).unwrap_or(0.0).clamp(0.0, (c.duration() - c.frame_dur()).max(0.0));
                let (x, y) = pk.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))).ok_or_else(|| anyhow::anyhow!("pick=x,y (fractions 0-1 or comp px)"))?;
                eng.pick(Some(&c.id), t, x, y)
            })();
            return match r {
                Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
                Err(e) => err_result(format!("{e:#}")),
            };
        }
        let r = (|| -> anyhow::Result<(Vec<u8>, String)> {
            let (p, _, active, _) = eng.snapshot();
            if let Some(view) = s(a, "view") {
                let comp = s(a, "comp").unwrap_or_else(|| active.clone());
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                let id = s(a, "id").ok_or_else(|| anyhow::anyhow!("view={view} needs id=<layer>.<mask> (e.g. id=c1.m1), or for view=points the camera-tracked clip (id=c1)"))?;
                let t = a["t"].as_f64().or(eng.ui().playhead).unwrap_or(0.0).clamp(0.0, (c.duration() - c.frame_dur()).max(0.0));
                let w = a["width"].as_u64().unwrap_or(512).clamp(64, 1920) as u32;
                if view == "points" || view == "track" || view == "tracks" {
                    let (pm, text) = eng.points_view(Some(&c.id), t, w.max(640), &id)?;
                    return Ok((encode::encode_jpeg(&pm, 82)?, text));
                }
                let overlay = match view.as_str() {
                    "matte" => false,
                    "overlay" => true,
                    o => anyhow::bail!("view must be matte, overlay or points, not {o}"),
                };
                let (pm, text) = eng.matte_view(Some(&c.id), t, w, &id, overlay)?;
                return Ok((encode::encode_jpeg(&pm, 82)?, text));
            }
            if let Some(name) = s(a, "ref") {
                let comp = s(a, "comp").unwrap_or_else(|| active.clone());
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                let t = a["t"].as_f64().or(eng.ui().playhead).unwrap_or(0.0).clamp(0.0, (c.duration() - c.frame_dur()).max(0.0));
                let w = a["width"].as_u64().unwrap_or(640).clamp(64, 1920) as u32;
                let (pm, text) = eng.ref_view(Some(&c.id), t, w, &name, a["split"].as_f64().unwrap_or(0.5))?;
                return Ok((encode::encode_jpeg(&pm, 82)?, text));
            }
            if let Some(kind) = s(a, "scope").filter(|k| crate::render::audio_scope::KINDS.contains(&k.as_str())) {
                let comp = s(a, "comp").unwrap_or_else(|| active.clone());
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                let range = s(a, "range").and_then(|r| r.split_once('-').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))));
                let w = a["width"].as_u64().unwrap_or(640).clamp(128, 1280) as u32;
                let (pm, text) = eng.audio_scope(Some(&c.id), &kind, s(a, "target").as_deref(), range, w)?;
                return Ok((encode::encode_jpeg(&pm, 82)?, text));
            }
            if let Some(kind) = s(a, "scope") {
                let comp = s(a, "comp").unwrap_or_else(|| active.clone());
                let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
                let t = a["t"].as_f64().or(eng.ui().playhead).unwrap_or(c.duration() / 2.0).clamp(0.0, (c.duration() - c.frame_dur()).max(0.0));
                let w = a["width"].as_u64().unwrap_or(if kind == "all" { 640 } else { 384 }).clamp(128, 1280) as u32;
                let h = if kind == "vectorscope" { w } else { w * 9 / 16 };
                let region = s(a, "region").map(|r| r.split(',').filter_map(|x| x.trim().parse::<f64>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 4).map(|v| (v[0], v[1], v[2], v[3]));
                let (pm, text) = eng.scope_in(Some(&c.id), t, &kind, w, h, region)?;
                return Ok((encode::encode_jpeg(&pm, 82)?, format!("{kind} t={}s\n{text}", crate::model::time::fmt_t(t))));
            }
            if let Some(spec) = s(a, "media") {
                let ids = crate::library::select_media(&p, &spec)?;
                let parse_range = |r: String| r.split_once('-').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?)));
                let (pm, cap) = if ids.len() == 1 && (a["n"].as_u64().unwrap_or(6) > 1 || a.get("range").is_some()) {
                    eng.media_strip(&ids[0], a["n"].as_u64().unwrap_or(6) as usize, s(a, "range").and_then(parse_range), a["width"].as_u64().unwrap_or(240) as u32)?
                } else {
                    let off = a["offset"].as_u64().unwrap_or(0) as usize;
                    let page: Vec<String> = ids.iter().skip(off).take(48).cloned().collect();
                    if page.is_empty() {
                        anyhow::bail!("offset {off} is past the {} matching media", ids.len());
                    }
                    let (pm, mut cap) = eng.media_sheet(&page, a["width"].as_u64().unwrap_or(if page.len() > 24 { 160 } else { 200 }) as u32)?;
                    if ids.len() > off + page.len() {
                        cap.push_str(&format!(" (of {}; next offset={})", ids.len(), off + page.len()));
                    }
                    (pm, cap)
                };
                return Ok((encode::encode_jpeg(&pm, 78)?, cap));
            }
            let comp = s(a, "comp").unwrap_or(active);
            let c = p.comp(&comp).ok_or_else(|| anyhow::anyhow!("no comp {comp}"))?;
            // default range: where the pictures are (a long music bed shouldn't stretch the sheet)
            let vis_end = c.vtracks().map(|t| t.end()).fold(0.0, f64::max);
            let dur = if vis_end > 0.0 { vis_end } else { c.duration().max(c.frame_dur()) };
            let times: Vec<f64> = if let Some(arr) = a["times"].as_array() {
                arr.iter().filter_map(|x| x.as_f64()).take(16).collect()
            } else if let Some(t) = a["t"].as_f64() {
                vec![t]
            } else {
                let n = a["n"].as_u64().unwrap_or(6).clamp(1, 16) as usize;
                let (r0, r1) = match s(a, "range").and_then(|r| r.split_once('-').map(|(x, y)| (x.trim().parse::<f64>().ok(), y.trim().parse::<f64>().ok()))) {
                    Some((Some(x), Some(y))) if y > x => (x, y),
                    _ => (0.0, dur),
                };
                (0..n).map(|i| r0 + (i as f64 + 0.5) * (r1 - r0) / n as f64).collect()
            };
            let full = c.duration().max(c.frame_dur());
            let times: Vec<f64> = times.into_iter().map(|t| t.clamp(0.0, (full - c.frame_dur()).max(0.0))).collect();
            if times.len() == 1 {
                let w = a["width"].as_u64().unwrap_or(512).clamp(64, 1920) as u32;
                let pm = eng.frame(Some(&c.id), times[0], w, false)?;
                let jpg = encode::encode_jpeg(&pm, 82)?;
                return Ok((jpg, format!("frame t={}s {}x{}", crate::model::time::fmt_t(times[0]), pm.width(), pm.height())));
            }
            let n = times.len();
            let tw = a["width"].as_u64().map(|w| w as u32).unwrap_or(if n <= 4 { 320 } else if n <= 9 { 240 } else { 200 }).clamp(64, 640);
            let cols = if c.h > c.w { n.min(6) } else { (n as f64).sqrt().ceil() as usize };
            let pm = eng.contact_sheet(Some(&c.id), &times, tw, cols)?;
            let jpg = encode::encode_jpeg(&pm, 78)?;
            Ok((jpg, format!("{n} frames at {}", times.iter().map(|t| crate::model::time::fmt_t(*t)).collect::<Vec<_>>().join(", "))))
        })();
        match r {
            Ok((jpg, caption)) => json!({"content": [
                {"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&jpg), "mimeType": "image/jpeg"},
                {"type": "text", "text": caption}
            ]}),
            Err(e) => err_result(format!("{e:#}")),
        }
    }

    fn t_graphic(&self, eng: &Arc<Engine>, a: &Value) -> Value {
        if a["source"].as_bool() == Some(true) {
            let Some(id) = s(a, "id") else { return err_result("source=true needs id: the graphic to read") };
            return match eng.graphic_source(&id) {
                Ok(t) => text_result(t),
                Err(e) => err_result(format!("{e:#}")),
            };
        }
        if a["refresh"].as_bool() == Some(true) || a["refresh"].is_array() {
            let ids = a["refresh"].as_array().map(|x| x.iter().filter_map(|v| v.as_str().map(String::from)).collect());
            return match eng.refresh_graphics(ids, "mcp") {
                Ok(t) => text_result(t),
                Err(e) => err_result(format!("{e:#}")),
            };
        }
        let req = graphic_req(a);
        match eng.graphic(req, "mcp") {
            Ok(o) => {
                let mut content = vec![];
                if let Some(jpg) = o.sheet {
                    content.push(json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&jpg), "mimeType": "image/jpeg"}));
                }
                content.push(json!({"type": "text", "text": o.text}));
                json!({"content": content})
            }
            Err(e) => err_result(format!("{e:#}")),
        }
    }

    fn t_check(&self, eng: &Arc<Engine>, a: &Value) -> Value {
        let e = &a["expect"];
        let aspect = e["aspect"].as_str().and_then(|x| {
            let (w, h) = x.split_once([':', 'x', '/'])?;
            Some(w.trim().parse::<f64>().ok()? / h.trim().parse::<f64>().ok()?)
        }).or_else(|| e["aspect"].as_f64());
        let o = crate::check::CheckOpts {
            comp: s(a, "comp"),
            target: s(a, "target"),
            expect: crate::check::Expect {
                dur: e["dur"].as_f64(),
                dur_tol: e["dur_tol"].as_f64(),
                size: e["size"].as_str().and_then(crate::ops::exec::parse_size),
                aspect,
                fps: e["fps"].as_f64(),
                lufs: e["lufs"].as_f64(),
                captions: e["captions"].as_bool(),
                music: e["music"].as_bool(),
                max_shot: e["max_shot"].as_f64(),
                min_shot: e["min_shot"].as_f64(),
            },
            audio: a["audio"].as_bool().unwrap_or(true),
            frames: a["frames"].as_bool().unwrap_or(true),
            fix: a["fix"].as_bool().unwrap_or(false),
            safe: a["safe"].as_f64(),
        };
        match eng.check(&o, "mcp") {
            Ok(r) => {
                let mut content = vec![];
                if let Some(jpg) = r.sheet {
                    content.push(json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(&jpg), "mimeType": "image/jpeg"}));
                }
                content.push(json!({"type": "text", "text": r.text}));
                json!({"content": content})
            }
            Err(e) => err_result(format!("{e:#}")),
        }
    }

    fn t_analyze(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let target = s(a, "target").ok_or_else(|| anyhow::anyhow!("analyze needs target"))?;
        let kind = s(a, "kind").ok_or_else(|| anyhow::anyhow!("analyze needs kind"))?;
        let mut opts = BTreeMap::new();
        if let Some(o) = a["params"].as_object() {
            for (k, v) in o {
                let vs = match v {
                    Value::String(x) => x.clone(),
                    other => other.to_string(),
                };
                opts.insert(k.clone(), vs);
            }
        }
        let (p, ..) = eng.snapshot();
        let single = p.media(&target).is_some() || p.item(&target).is_some();
        if !single {
            let ids = crate::library::select_media(&p, &target)?;
            if ids.len() > 1 {
                return eng.analyze_many(&ids, &kind, &opts);
            }
        }
        let (mid, v) = eng.analyze(&target, &kind, &opts)?;
        Ok(format!("{mid} {kind}: {}", crate::analyze::summarize(&kind, &v, 60)))
    }

    fn t_render(&self, eng: &Arc<Engine>, a: &Value) -> anyhow::Result<String> {
        let action = s(a, "action").unwrap_or_else(|| "start".into());
        match action.as_str() {
            "list" => {
                let jobs = eng.jobs.lock();
                if jobs.is_empty() {
                    return Ok("no renders".into());
                }
                Ok(jobs.iter().map(|j| j.status().to_string()).collect::<Vec<_>>().join("\n"))
            }
            "status" | "cancel" => {
                let id = s(a, "id").or_else(|| eng.jobs.lock().last().map(|j| j.id.clone())).ok_or_else(|| anyhow::anyhow!("no render jobs"))?;
                let j = eng.job(&id).ok_or_else(|| anyhow::anyhow!("no job {id}"))?;
                if action == "cancel" {
                    j.prog.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Ok(j.status().to_string())
            }
            _ => {
                let (t0, t1) = match s(a, "range") {
                    Some(r) => eng.render_range(&s(a, "comp").unwrap_or_default(), &r)?,
                    None => (0.0, 0.0),
                };
                let opts = RenderOpts {
                    comp: s(a, "comp").unwrap_or_default(),
                    t0,
                    t1,
                    preset: s(a, "preset").unwrap_or_else(|| "mp4".into()),
                    out: s(a, "out").map(std::path::PathBuf::from).unwrap_or_default(),
                    scale: a["scale"].as_f64().unwrap_or(1.0) as f32,
                    hw: s(a, "hw").unwrap_or_else(|| "auto".into()),
                };
                let job = eng.start_render(opts)?;
                if a["wait"].as_bool().unwrap_or(false) {
                    let start = std::time::Instant::now();
                    while job.result.lock().is_none() && start.elapsed().as_secs() < 600 {
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                }
                Ok(job.status().to_string())
            }
        }
    }
}

/// Parses `graphic` tool / API arguments.
pub fn graphic_req(a: &Value) -> crate::gfx::GraphicReq {
    let mut vars = BTreeMap::new();
    // a field set to null goes back to its default
    let mut unset: Vec<String> = a["unset"].as_array().map(|x| x.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    if let Some(o) = a["vars"].as_object() {
        for (k, v) in o {
            match v {
                Value::Null => unset.push(k.clone()),
                Value::String(x) => {
                    vars.insert(k.clone(), x.clone());
                }
                other => {
                    vars.insert(k.clone(), other.to_string());
                }
            }
        }
    }
    crate::gfx::GraphicReq {
        html: s(a, "html"),
        name: s(a, "name"),
        dur: a["dur"].as_f64(),
        size: s(a, "size").and_then(|x| crate::ops::exec::parse_size(&x)),
        fps: a["fps"].as_f64(),
        alpha: a["alpha"].as_bool(),
        vars,
        unset,
        id: s(a, "id"),
        from: s(a, "from"),
        place: s(a, "place"),
        replace: s(a, "replace"),
        preview: a["preview"].as_u64().unwrap_or(6) as usize,
        at: a["at"].as_f64(),
        editable: a["editable"].as_bool(),
    }
}

/// Ready-made requests (MCP prompts) for common jobs; clients show them as commands.
pub struct Prompt {
    pub name: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub args: &'static [(&'static str, &'static str, bool)],
    pub build: fn(&dyn Fn(&str) -> Option<String>) -> String,
}

fn opt(v: Option<String>, d: &str) -> String {
    v.unwrap_or_else(|| d.to_string())
}

pub fn prompts() -> Vec<Prompt> {
    vec![
        Prompt {
            name: "edit-folder",
            title: "Edit a video from a folder",
            desc: "Turn a folder of footage into a finished edit, start to finish.",
            args: &[("folder", "folder with the footage", true), ("brief", "what to make (topic, tone, audience)", true), ("length", "target length in seconds", false), ("format", "16:9, 9:16 or 1:1", false), ("music", "music file or folder (optional)", false)],
            build: |g| {
                format!(
                    "Use MoodCut to make this video: {brief}.\nFootage: {folder}. Target length: {len}. Format: {fmt}. Music: {music}.\n\
                     Direct it like a top creative director: read help('direction') (and help('features') for which tool serves each choice), \
                     write a five-line treatment, then read help('style') and the closest help('recipes'), then follow help('workflow') \
                     end to end: import and look at the footage (poster sheets, transcripts), plan a structure with a hook in the first 2 seconds, \
                     set a brand kit and one look, assemble, polish (titles with one consistent entrance, captions if there is speech), add sound \
                     design (help sfx), mix to -14 LUFS, then run check with the platform target and expect (duration and size) and fix everything \
                     it reports, including craft notes. Render with the matching preset. Don't ask me questions unless something essential is \
                     missing; make confident creative choices and tell me what you made and why.",
                    brief = opt(g("brief"), "a short video"),
                    folder = opt(g("folder"), "?"),
                    len = g("length").map(|l| format!("{l} s")).unwrap_or_else(|| "whatever suits the material".into()),
                    fmt = opt(g("format"), "16:9"),
                    music = opt(g("music"), "choose from the footage folder if there is any, otherwise none"),
                )
            },
        },
        Prompt {
            name: "talking-head",
            title: "Clean up a talking-head video",
            desc: "Remove pauses, grade, add captions, name tag, music bed and loudness for a speech-led video.",
            args: &[("file", "the video file", true), ("name", "speaker name for a lower third", false), ("captions", "caption style: bold, box, minimal or none", false), ("music", "music file (optional)", false)],
            build: |g| {
                format!(
                    "In MoodCut, edit the talking-head video {file}: import it, remove silences (autocut silence), color correct, \
                     add {cap} captions, {name}add the music {music} ducked under the voice, set loudness to -14 LUFS, \
                     run check (fix what it finds), and render for YouTube. Tell me the final length and what changed.",
                    file = opt(g("file"), "?"),
                    cap = opt(g("captions"), "bold"),
                    name = g("name").map(|n| format!("a lower third for {n} near the start (graphic tool), ")).unwrap_or_default(),
                    music = opt(g("music"), "(none given: skip music)"),
                )
            },
        },
        Prompt {
            name: "social-cutdown",
            title: "Vertical social cut-down",
            desc: "Make a 9:16 short from the current edit: tighter pacing, captions, hook.",
            args: &[("length", "max length in seconds (default 45)", false), ("platform", "tiktok, reels or shorts", false)],
            build: |g| {
                format!(
                    "In MoodCut, make a vertical {plat} version of the current edit, at most {len} s: keep the strongest moments \
                     (hook in the first 1-2 seconds, read help('platforms')), reframe 9:16 with a blurred fill, tighten the pacing (shots \
                     0.8-2 s, something new every 3-5 s), keep text and faces out of the app's UI zones, add punchy captions if there is speech \
                     (captions V1 style=punch), add sound design on the cuts that move, then check target=reels expect={{size: '1080x1920', \
                     dur: {len}}} with fix and render preset=social.",
                    plat = opt(g("platform"), "short-form"),
                    len = opt(g("length"), "45"),
                )
            },
        },
        Prompt {
            name: "reel",
            title: "Instagram Reel / TikTok / Short",
            desc: "A scroll-stopping vertical video from footage: hook, punchy captions, pattern interrupts, sound design.",
            args: &[("footage", "folder or files", true), ("brief", "topic, tone, audience, call to action", true), ("length", "seconds (default 30)", false), ("platform", "reels, tiktok or shorts", false), ("brand", "brand colors/font, or a vibe", false), ("music", "music file (optional)", false)],
            build: |g| {
                format!(
                    "Make a {plat} in MoodCut: {brief}. Footage: {footage}. Length about {len} s. Brand: {brand}. Music: {music}.\n\
                     Read help('style'), help('platforms') and the reel-talk recipe in help('recipes') first. Build a 1080x1920 comp. \
                     Open with the strongest moment and an on-screen hook within the first 6 frames (slamIn or wordPop, with a hit). \
                     Keep shots 0.8-2 s and change something every 3-5 s (punch-ins on jump cuts, b-roll with whooshes, text pops). \
                     Captions last: captions V1 style=punch words=2 inside the safe zone. One look, the brand kit, one transition type, \
                     music ducked under speech, -14 LUFS. End on a loop or a 1-2 s CTA. Then check target={plat} with expect size 1080x1920, \
                     fix everything (craft notes too), look at a preview n=12 like a viewer, and render preset=social.",
                    plat = opt(g("platform"), "reels"),
                    brief = opt(g("brief"), "?"),
                    footage = opt(g("footage"), "?"),
                    len = opt(g("length"), "30"),
                    brand = opt(g("brand"), "choose a brand preset that fits the brief"),
                    music = opt(g("music"), "use one from the footage folder if there is any"),
                )
            },
        },
        Prompt {
            name: "youtube-video",
            title: "YouTube video",
            desc: "A polished YouTube edit: cold open, tight talking head with b-roll, lower thirds, chapters, sound design.",
            args: &[("footage", "folder or files", true), ("brief", "topic and audience", true), ("length", "target minutes or seconds", false), ("music", "music file or folder (optional)", false)],
            build: |g| {
                format!(
                    "Edit a YouTube video in MoodCut: {brief}. Footage: {footage}. Target length: {len}. Music: {music}.\n\
                     Read help('style') and the youtube-talk recipe in help('recipes'). Transcribe the talking head and cut the story from the \
                     transcript (strongest claim first as a 5-15 s cold open), autocut silence and punch in on every few jump cuts, b-roll or a \
                     graphic every 5-10 s starting on the word it shows, a lower third for each speaker, chapter markers and chapter titles, one \
                     look and one transition style, subtle music ducked under speech, sound design on b-roll entries and titles, -14 LUFS. Keep \
                     the last 15-20 s clear for end-screen elements. check target=youtube with expect, fix everything, then render preset=youtube \
                     and preset=chapters.",
                    brief = opt(g("brief"), "?"),
                    footage = opt(g("footage"), "?"),
                    len = opt(g("length"), "whatever the story needs (tight)"),
                    music = opt(g("music"), "optional: only if it helps"),
                )
            },
        },
        Prompt {
            name: "promo",
            title: "Product / brand promo",
            desc: "A launch film or ad with kinetic typography, motion design and a CTA end card.",
            args: &[("footage", "product shots / footage", true), ("brief", "product, the one message, call to action", true), ("brand", "brand font and colors (or a vibe)", false), ("length", "6, 15 or 30 s (default 15)", false), ("format", "16:9, 9:16, 1:1 or 4:5", false), ("music", "music file", false)],
            build: |g| {
                format!(
                    "Make a {len} s {fmt} promo in MoodCut: {brief}. Footage: {footage}. Brand: {brand}. Music: {music}.\n\
                     Read help('style'), help('brand') and the promo recipe in help('recipes'). Set the brand kit first. Product or claim within \
                     3 s, one message, kinetic typography on the beat (one word or short line per beat, the same entrance style throughout), \
                     product shots with camera moves or parallax, a designed end card with logo and CTA for the last 2-3 s. Use the graphic tool \
                     (HTML with var(--brand-*) colors) for anything the templates can't do. Sound design on every typographic hit and \
                     transition, a riser into the logo. check with expect (duration, size), fix, render.",
                    len = opt(g("length"), "15"),
                    fmt = opt(g("format"), "16:9"),
                    brief = opt(g("brief"), "?"),
                    footage = opt(g("footage"), "?"),
                    brand = opt(g("brand"), "pick a preset that fits"),
                    music = opt(g("music"), "choose from the footage folder if any"),
                )
            },
        },
        Prompt {
            name: "montage",
            title: "Cinematic music montage",
            desc: "Travel, event or brand-film montage cut to the music with ramps, whips and a film look.",
            args: &[("footage", "folder or files", true), ("music", "the track", true), ("length", "seconds (default: the music phrase that fits)", false), ("look", "kodak, fuji, warm, moody...", false), ("title", "title text (optional)", false)],
            build: |g| {
                format!(
                    "Cut a cinematic montage in MoodCut from {footage} to {music}. Length {len}. Look: {look}. {title}\n\
                     Read help('style') and the montage recipe in help('recipes'). Look at every clip (poster sheets, filmstrips) and pick the \
                     best 1-3 s of each (action, light, faces); order them as a story (establishing -> details -> people -> peak -> ending). Find \
                     the beats and the drop; cut every 2-4 beats, faster after the drop, speed ramps into the drop with a riser ending on it and \
                     a boom on it, whips with whooshes between locations, one look with grain and letterbox, end on the music's ending. check, \
                     fix, render preset=youtube (and a 9:16 version with reframe if useful).",
                    footage = opt(g("footage"), "?"),
                    music = opt(g("music"), "?"),
                    len = opt(g("length"), "a natural phrase of the music"),
                    look = opt(g("look"), "kodak"),
                    title = g("title").map(|t| format!("Title: '{t}' (cinematic, wide tracking, trackIn).")).unwrap_or_default(),
                )
            },
        },
        Prompt {
            name: "motion-graphic",
            title: "Design a motion graphic",
            desc: "Design an animated graphic in HTML/CSS/JS, render it with alpha and place it.",
            args: &[("brief", "what the graphic shows and its style", true), ("dur", "seconds (default 4)", false), ("at", "timeline time to place it (optional)", false)],
            build: |g| {
                format!(
                    "Design this motion graphic for my MoodCut edit with the graphic tool: {brief}. Duration {dur} s. \
                     Read help('graphics') first. Use a polished, modern style with eased entrance and exit animations (the exit timed from \
                     var(--mc-dur)), keep text in the title-safe area, and make every text and color I may want to change a {{{{name|default}}}} \
                     field so I can edit it without code. Check the returned contact sheet; fix anything off (overflow, timing, JS errors) \
                     with id= and render again. {place}",
                    brief = opt(g("brief"), "?"),
                    dur = opt(g("dur"), "4"),
                    place = g("at").map(|t| format!("Place it at {t} s on a track above the video.")).unwrap_or_else(|| "Then place it where it fits best in the edit.".into()),
                )
            },
        },
        Prompt {
            name: "color-grade",
            title: "Color grade with scopes",
            desc: "Balance and grade the edit shot by shot, measuring with the Lumetri scopes.",
            args: &[("look", "the look to aim for (natural, cinematic, warm, teal-orange, moody...)", false), ("target", "web or broadcast (broadcast keeps levels legal)", false)],
            build: |g| {
                format!(
                    "Color grade my MoodCut edit like a colorist, aiming for a {look} look. Read help('grade'), help('scopes') and help('masks'). \
                     For every distinct shot on the main video track: preview scope=all at its middle (scope=falsecolor reads exposure at a glance); \
                     log footage gets color <clip> input=<profile> first, a cast gets color <clip> wb=auto (or wb=pick:x,y on something white). \
                     Correct (exposure, whites/blacks, contrast until luma sits about 2-98% without clipping), then grade the hero shot: the look \
                     (color preset, colorwheels, filmcurve, softclip), windows for faces or skies (mask <clip> ellipse window; track <clip>.m1 \
                     when the subject moves; fx ... mask=m1) and qualifiers (mask <clip> hsl hue=25 window to protect skin). Save it as a shared \
                     grade (grade save look from=<hero>; grade apply look <others>) and a still (still save hero from=<hero>), then \
                     match <others> to=still:hero and confirm with preview ref=hero. {legal}Summarize the grade per shot (view what=grade).",
                    look = opt(g("look"), "natural, polished"),
                    legal = if g("target").is_some_and(|t| t.contains("broad")) { "Finish with fx <all clips> legalize and a scope check (outside 16-235 must be ~0%). " } else { "" },
                )
            },
        },
        Prompt {
            name: "roto-and-track",
            title: "Rotoscope and track",
            desc: "Isolate a moving subject with a tracked mask, refine it by eye, and use it for a grade, a blur or a composite.",
            args: &[("clip", "the clip id", true), ("subject", "what to isolate (a face, a product, the sky...)", true), ("use", "what the mask is for (grade, blur, replace a screen...)", false)],
            build: |g| {
                format!(
                    "Isolate {subject} in {clip} for {usage}. Read help('masks') and help('tracking'). Find a frame where it is clear \
                     (preview t=..), draw a mask around it (an ellipse or a path; add window if it limits effects rather than cutting), \
                     check it with preview view=overlay id={clip}.m1, then track {clip}.m1 (mode=similarity if it turns or scales). \
                     Look at every !lost range with view=overlay and fix it with mask {clip}.m1 pt <n> x,y at=<t> or kf {clip}.m1 offset ..., \
                     then check the matte with view=matte at three points. For a screen replacement use track {clip} corners=... to=cornerpin \
                     on=<layer>. Apply the effect with mask=m1 (or m1*m2 with a qualifier) and show the result.",
                    clip = opt(g("clip"), "c1"),
                    subject = opt(g("subject"), "the subject"),
                    usage = opt(g("use"), "a local grade"),
                )
            },
        },
        Prompt {
            name: "audio-mix",
            title: "Mix the audio",
            desc: "Route dialogue, music and effects to buses, repair and match the dialogue, and deliver at a loudness target.",
            args: &[("target", "loudness target: web (-14), podcast (-16), broadcast (-23)", false)],
            build: |g| {
                let lufs = match g("target").map(|t| t.to_ascii_lowercase()) {
                    Some(t) if t.contains("broad") => "-23",
                    Some(t) if t.contains("pod") => "-16",
                    _ => "-14",
                };
                format!(
                    "Mix my MoodCut edit like a dialogue mixer. Read help('mix'). Start with view what=mix and preview scope=mix. \
                     Make buses for dialogue, music and effects (bus add B1 name=Dialogue ...) and route every track (track set <track> out=<bus>). \
                     Repair the dialogue (repair <track>, roomtone <track> after autocuts), match speakers (match <clip> to=<clip> eq loudness), \
                     process the dialogue bus (afx B1 rack=podcast-voice or your own chain), give it a shared reverb only if the room needs one \
                     (bus add B4 name=Verb, afx B4 rack=room-verb, send <track> B4 -20dB), duck the music bus under it (duck B2 by=B1), \
                     and automate levels where needed (kf <track> vol ...). Measure again with preview scope=mix: dialogue about -18 LUFS \
                     before the master, music 8-15 LU under it, no clipping, correlation above 0. Finish with master lufs={lufs} limiter=1 \
                     truepeak=1, run check, and offer render preset=stems."
                )
            },
        },
        Prompt {
            name: "creative-direction",
            title: "Direct a video from a brief",
            desc: "Creative-director workflow: brief, concept and treatment first, then a designed edit, reviewed and checked before delivery.",
            args: &[("brief", "what it is for, who it is for, the message", true), ("platform", "reels, tiktok, shorts, youtube, social, ad or broadcast", false), ("footage", "folder or media ids to use (optional)", false), ("brand", "brand font and colors, or a brand preset (optional)", false), ("length", "target length in seconds (optional)", false)],
            build: |g| {
                format!(
                    "Be the creative director and editor for this in MoodCut: {brief}.\nPlatform: {platform}. Footage: {footage}. Brand: {brand}. Length: {len}.\n\
                     First read help('direction') and help('features'). Look at the material before deciding anything (poster sheets, filmstrips, \
                     transcripts), and only describe what you have seen. Then write me the brief in four lines, a concept in one line and a five-line \
                     treatment (structure with timings, look, type and motion, sound), and build it: bottom-up as in help('workflow'), using only \
                     commands from help and ids from MoodCut's replies. Review it as the audience and as the client (preview contact sheets, check \
                     with the platform target and expect), fix the three biggest problems, check again, and render. Report the concept, your key \
                     choices and why, what check and the previews confirmed, and anything you could not do or verify. Ask me only for facts you \
                     can't know (names, claims, prices, logos); make the creative decisions yourself.",
                    brief = opt(g("brief"), "a short video"),
                    platform = opt(g("platform"), "choose from the brief and say why"),
                    footage = opt(g("footage"), "the project's media library"),
                    brand = opt(g("brand"), "none given: choose a brand preset that fits the brief"),
                    len = g("length").map(|l| format!("{l} s")).unwrap_or_else(|| "what suits the platform and the material".into()),
                )
            },
        },
        Prompt {
            name: "review",
            title: "Review and fix the edit",
            desc: "Quality-check the current edit like a finishing editor and fix the problems.",
            args: &[("target", "web, podcast or broadcast (default web)", false)],
            build: |g| {
                format!(
                    "Review my current MoodCut edit like a finishing editor: run check target={t}, look at the problem frames and a \
                     preview n=8 contact sheet, apply the safe fixes, fix the rest by hand (pacing, continuity, text, audio), then check \
                     again until clean. Summarize what you changed.",
                    t = opt(g("target"), "web")
                )
            },
        },
    ]
}
