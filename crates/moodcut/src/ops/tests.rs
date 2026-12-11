use super::exec::{run, Env};
use super::outline;
use crate::model::anim::Ease;
use crate::model::project::*;
use anyhow::{bail, Result};
use std::collections::BTreeMap;

struct Mock;

impl Env for Mock {
    fn sfx(&self, kind: &str, dur: f64, pitch: f64, seed: u64) -> Result<Media> {
        let k = crate::sfx::kind(kind).unwrap();
        let mut m = self.probe(&format!("/sfx/{}", crate::sfx::file_name(k, dur, pitch, seed)))?;
        m.dur = dur;
        Ok(m)
    }
    fn probe(&self, path: &str) -> Result<Media> {
        let name = path.rsplit(['/', '\\']).next().unwrap().to_string();
        let (kind, dur, hv, ha) = if name.ends_with(".mp3") || name.ends_with(".wav") {
            (MediaKind::Audio, 60.0, false, true)
        } else if name.ends_with(".png") || name.ends_with(".jpg") {
            (MediaKind::Image, 0.0, true, false)
        } else if name.starts_with("missing") {
            bail!("file not found: {path}")
        } else {
            (MediaKind::Video, 30.0, true, true)
        };
        Ok(Media {
            id: String::new(),
            path: path.into(),
            name,
            kind,
            dur,
            w: 1920,
            h: 1080,
            fps: 30.0,
            has_video: hv,
            has_audio: ha,
            alpha: false,
            channels: 2,
            rate: 48000,
            codec: "h264".into(),
            size: 1,
            mtime: 1,
            gfx: None,
            tags: vec![],
            note: String::new(),
            color: String::new(),
        })
    }
    fn analyze(&self, _p: &Project, _m: &str, kind: &str, _o: &BTreeMap<String, String>) -> Result<serde_json::Value> {
        Ok(match kind {
            "silence" => serde_json::json!({"silences": [[2.0, 4.0], [10.0, 10.3], [20.0, 25.0]]}),
            "scenes" => serde_json::json!({"cuts": [5.0, 12.0]}),
            "loudness" => serde_json::json!({"lufs": -18.0}),
            "beats" => serde_json::json!({"bpm": 120.0, "beats": (0..120).map(|i| i as f64 * 0.5).collect::<Vec<_>>()}),
            "transcript" => serde_json::json!({"segments": [
                {"s": 0.5, "e": 3.0, "text": "Hello world this is MoodCut.", "words": [
                    {"w": "Hello", "s": 0.5, "e": 0.9}, {"w": "world", "s": 0.9, "e": 1.3}, {"w": "this", "s": 1.4, "e": 1.6},
                    {"w": "is", "s": 1.6, "e": 1.8}, {"w": "MoodCut.", "s": 1.8, "e": 2.6}]}
            ]}),
            "camtrack" => mock_camera_solve(),
            "planar" => mock_planar(),
            "track" => serde_json::json!({"kind": "region", "samples": [[0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.95], [1.0, 1.0, 0.0, 0.02, 0.0, 1.0, 0.01, 0.9]]}),
            "stabilize" => mock_stabilize(),
            "audio" => mock_audio(),
            _ => bail!("no analysis {kind}"),
        })
    }
}

/// A camera dollying right while panning a little, and four points (three
/// of them on a floor below the camera).
pub(crate) fn mock_camera_solve() -> serde_json::Value {
    serde_json::json!({
        "kind": "camera", "w": 960, "h": 540, "fps": 30.0, "f": 900.0, "rms": 0.4, "nodal": false, "keyframes": 3, "reference": 0,
        "frames": [[0.0, 0, 0, 0, 0, 0, 0], [1.0, 0, 0.05, 0, 0.1, 0, 0], [2.0, 0, 0.1, 0, 0.2, 0, 0]],
        "points": [[0.0, 0.3, 1.0, 0.2, 30], [0.3, 0.32, 1.2, 0.3, 25], [-0.3, 0.28, 1.1, 0.3, 20], [0.1, -0.1, 1.4, 0.5, 10]]
    })
}

/// Four seconds of music: a bass hit every half second over a quiet high tone.
pub(crate) fn mock_audio() -> serde_json::Value {
    let sr = 48000usize;
    let pcm: Vec<[f32; 2]> = (0..sr * 4)
        .map(|i| {
            let t = i as f32 / sr as f32;
            let env = (-(t % 0.5) * 14.0).exp();
            let s = (t * 2.0 * std::f32::consts::PI * 60.0).sin() * env * 0.8 + (t * 2.0 * std::f32::consts::PI * 3000.0).sin() * 0.03;
            [s, s * 0.7]
        })
        .collect();
    crate::analyze::audio_features(&pcm)
}

/// A handheld camera jittering left and right, one weak frame in the middle.
pub(crate) fn mock_stabilize() -> serde_json::Value {
    let frames: Vec<serde_json::Value> = (1..60)
        .map(|k| {
            let dx = if k % 2 == 1 { 0.008 } else { -0.008 };
            serde_json::json!([k as f64 / 30.0, 1.0, 0.0, dx, 0.002, 1.0, 0.0, dx, 0.0, 1.0, 0.002, 0.0, 0.0, if k == 30 { 0.1 } else { 0.9 }])
        })
        .collect();
    serde_json::json!({"kind": "stabilize", "w": 640, "h": 360, "fps": 30.0, "t0": 0.0, "frames": frames})
}

/// A plane drifting right and down; confidence drops at the end.
pub(crate) fn mock_planar() -> serde_json::Value {
    serde_json::json!({"kind": "planar", "mode": "perspective", "fps": 30.0, "samples": [
        [0.0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0.95],
        [1.0, 1, 0, 0.01, 0, 1, 0.005, 0, 0, 1, 0.9],
        [2.0, 1, 0, 0.02, 0, 1, 0.01, 0, 0, 1, 0.3]
    ]})
}

fn proj() -> Project {
    Project::new("Test", 1920, 1080, 30.0)
}

fn ok(p: &mut Project, s: &str) -> Vec<String> {
    match run(p, &Mock, "s1", s) {
        Ok(o) => o.log,
        Err(e) => panic!("script failed: {e}\nscript:\n{s}"),
    }
}

fn err(p: &mut Project, s: &str) -> String {
    match run(p, &Mock, "s1", s) {
        Ok(o) => panic!("expected error, got {:?}", o.log),
        Err(e) => e.to_string(),
    }
}

#[test]
fn append_and_cut() {
    let mut p = proj();
    let log = ok(&mut p, "import /v/a.mp4 /v/b.mp4\nappend m1[0-10] m2[5-15]\ncut c1 at=4");
    assert!(log.iter().any(|l| l.starts_with("+c1")), "{log:?}");
    let c = p.main_comp().unwrap();
    let v1 = c.track("V1").unwrap();
    assert_eq!(v1.items.len(), 3);
    let right = &v1.items[1];
    assert_eq!(right.start, 4.0);
    assert_eq!(right.src_in, 4.0);
    assert_eq!(v1.items[2].start, 10.0);
    assert_eq!(v1.items[2].src_in, 5.0);
}

#[test]
fn overlap_errors_and_auto_track() {
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4");
    let e = err(&mut p, "add m1 V1 at=5");
    assert!(e.contains("overlaps"), "{e}");
    ok(&mut p, "add m1 at=5 dur=2");
    let c = p.main_comp().unwrap();
    assert_eq!(c.track("V2").unwrap().items.len(), 1);
}

#[test]
fn ripple_delete_and_trim() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/a.mp4[10-15] /v/a.mp4[20-25]");
    ok(&mut p, "del c2 ripple");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert_eq!(v1.len(), 2);
    assert_eq!(v1[1].start, 5.0);
    ok(&mut p, "trim c1 start=+1 end=-1");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert_eq!(v1[0].start, 1.0);
    assert_eq!(v1[0].src_in, 1.0);
    assert_eq!(v1[0].dur, 3.0);
}

#[test]
fn text_shape_anim_fx() {
    let mut p = proj();
    let log = ok(
        &mut p,
        "add /v/a.mp4\ntext 'Hello World' at=1 dur=3 size=120 color=#ff0 enter=fadeUp exit=fadeDown as=title\nshape rect w=400 h=100 fill=red at=0 dur=2 radius=20 enter=popIn\nanim title pulse\nfx c1 blur radius=8\nkf c1.f1 radius 0:0 1:20@outCubic\ncolor c1 cinematic\nmask c1 ellipse w=0.6 h=0.6 feather=40 invert",
    );
    assert!(log.iter().any(|l| l.contains("text 'Hello World'")), "{log:?}");
    let t = p.item("title").unwrap();
    assert_eq!(t.kind, ItemKind::Text);
    assert_eq!(t.anims.len(), 2);
    assert!(t.props["scale"].x.is_some());
    let c1 = p.item("c1").unwrap();
    assert_eq!(c1.fx[0].props["radius"].k.len(), 2);
    assert!(c1.fx.iter().any(|f| f.kind == "lumetri"));
    assert!(c1.fx.iter().any(|f| f.kind == "vignette"));
    assert_eq!(c1.masks.len(), 1);
    // text is on a track above the video
    let (_, ti, _) = p.locate("title").unwrap();
    assert_eq!(p.comps[0].tracks[ti].id, "V2");
}

#[test]
fn transitions() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/a.mp4[5-10] /v/a.mp4[10-15]");
    ok(&mut p, "tr c1 c2 wipeleft 0.8; tr c3 out fadeblack 1");
    let c1 = p.item("c1").unwrap();
    let t = c1.tout.as_ref().unwrap();
    assert_eq!(t.kind, "wipe");
    assert_eq!(t.props["dir"].str(), "left");
    ok(&mut p, "tr V1 dissolve 0.4");
    assert_eq!(p.item("c2").unwrap().tout.as_ref().unwrap().kind, "dissolve");
    let e = err(&mut p, "tr c1 c3 dissolve");
    assert!(e.contains("adjacent"), "{e}");
}

#[test]
fn typo_hints() {
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4");
    assert!(err(&mut p, "fx c1 gausian").contains("blur") || err(&mut p, "fx c1 gausian").contains("gaussian"));
    assert!(err(&mut p, "set c1 opactiy=0.5").contains("opacity"));
    assert!(err(&mut p, "trm c1 end=3").contains("trim"));
    assert!(err(&mut p, "set c1 blend=scren").contains("screen"));
    assert!(err(&mut p, "set c9 opacity=1").contains("unknown item"));
}

#[test]
fn transactional_failure_reports_line() {
    let mut p = proj();
    let e = err(&mut p, "add /v/a.mp4\nset c1 opacity=0.5\nbogus thing");
    assert!(e.starts_with("line 3"), "{e}");
}

#[test]
fn macros_work() {
    let mut p = proj();
    ok(&mut p, "add /v/talk.mp4");
    let log = ok(&mut p, "autocut silence c1");
    assert!(log.iter().any(|l| l.contains("removed")), "{log:?}");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert!(v1.len() >= 3);
    // contiguous after ripple
    for w in v1.windows(2) {
        assert!((w[0].end() - w[1].start).abs() < 1e-6);
    }
    ok(&mut p, "captions c1 words=2");
    assert!(p.main_comp().unwrap().items().filter(|i| i.kind == ItemKind::Text).count() >= 2);
    ok(&mut p, "title lowerthird text='Jane Doe' sub='CEO' at=1");
    assert!(p.comps.len() >= 2);
    ok(&mut p, "beats /a/music.mp3");
    assert!(p.main_comp().unwrap().markers.len() > 10);
    ok(&mut p, "reframe 9:16 mode=blur");
    let last = p.comps.last().unwrap();
    assert_eq!((last.w, last.h), (1080, 1920));
}

#[test]
fn montage_and_keep() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4 /v/b.mp4 /i/c.png /a/music.mp3");
    let log = ok(&mut p, "montage m1,m2,m3 music=m4 beats=4 dur=8");
    assert!(log.iter().any(|l| l.contains("montage")), "{log:?}");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert_eq!(v1.len(), 4);
    let mut p2 = proj();
    ok(&mut p2, "keep /v/a.mp4 1-3,5-8");
    assert_eq!(p2.main_comp().unwrap().track("V1").unwrap().items.len(), 2);
}

#[test]
fn outline_is_compact() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[0-5]\ntext 'Hi' at=0 dur=2\ntr c1 c2 dissolve 0.5\nadd /a/music.mp3 vol=-12");
    let o = outline::timeline(&p, "s1", "s1", 1);
    assert!(o.contains("V1: c1 m1 0-5 >dissolve:0.5 | c2 m2 5-10"), "{o}");
    assert!(o.contains("A1: c4 m3 0-60 vol=-12"), "{o}");
    assert!(o.len() < 400, "{}", o.len());
}

#[test]
fn speed_and_freeze() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-10] /v/b.mp4[0-5]");
    ok(&mut p, "speed c1 2x ripple");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert_eq!(v1[0].dur, 5.0);
    assert_eq!(v1[1].start, 5.0);
    ok(&mut p, "freeze c1 at=2 dur=1");
    let v1 = &p.main_comp().unwrap().track("V1").unwrap().items;
    assert_eq!(v1.len(), 4);
    assert_eq!(v1[1].start, 2.0);
    assert!(v1[1].props["hold"].v.bool());
    assert_eq!(v1[1].src_in, 4.0);
    assert_eq!(v1[3].start, 6.0);
}

#[test]
fn parent_and_precomp() {
    let mut p = proj();
    ok(&mut p, "shape rect pos=500,500 at=0 dur=4 as=box\ntext 'Label' pos=600,500 at=0 dur=4 as=lab\nparent lab box");
    let lab = p.item("lab").unwrap();
    assert_eq!(lab.props["pos"].v.vec(), (100.0, 0.0));
    ok(&mut p, "precomp box,lab name=Group");
    assert_eq!(p.comps.len(), 2);
    assert!(p.main_comp().unwrap().items().any(|i| i.kind == ItemKind::Comp));
}

#[test]
fn overlay_templates_sit_on_top_of_the_current_comp() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[0-5]\ntext 'Hi' at=0 dur=5");
    let log = ok(&mut p, "title lightleak at=2 dur=3 as=leak\nset $ opacity=50%\ntitle vignette");
    assert!(log.iter().any(|l| l.contains("lightleak V3 2-5")), "{log:?}");
    assert_eq!(p.comps.len(), 1, "overlays must not create precomps");
    let c = p.main_comp().unwrap();
    let leak = &c.track("V3").unwrap().items[0];
    assert_eq!((leak.kind, leak.name.as_deref()), (ItemKind::Solid, Some("leak")));
    assert!(leak.props.contains_key("opacity"), "$ should refer to the overlay layer");
    let vig = &c.track("V4").unwrap().items[0];
    assert_eq!((vig.kind, vig.start, vig.dur), (ItemKind::Adjust, 0.0, 10.0));
}

#[test]
fn timed_anim_on_a_track_hits_the_clip_under_the_time() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/a.mp4[5-10] /v/a.mp4[10-15]");
    let log = ok(&mut p, "anim V1 punch at=7");
    assert_eq!(log.iter().filter(|l| l.contains("anim punch")).count(), 1, "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("~c2 anim")), "{log:?}");
    let e = err(&mut p, "anim V1 punch at=20");
    assert!(e.contains("nothing in V1"), "{e}");
}

#[test]
fn quote_round_trips_through_the_lexer() {
    for s in [r"C:\Users\me\new\talk.mp4", r"\\nas\clips\a.mov", r"clips\take1.mov", "it's \"quoted\"", "two\nlines", r"back\slash text", r"\note"] {
        let script = format!("text {}", super::lex::quote(s));
        let c = super::lex::parse_script(&script).unwrap();
        assert_eq!(c[0].pos(), vec![s], "{script}");
    }
}

#[test]
fn repeated_log_lines_are_compacted_and_ranges_resolve() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-2] /v/a.mp4[2-4] /v/a.mp4[4-6] /v/a.mp4[6-8] /v/a.mp4[8-10]");
    let log = ok(&mut p, "color V1 bw");
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].starts_with("~c1..c5.f1 "), "{log:?}");
    let log = ok(&mut p, "fx c2..c4 blur");
    assert!(log[0].starts_with("+c2..c4.f2 blur"), "{log:?}");
    assert!(err(&mut p, "fx c7..c9 blur").contains("no items in range"));
    // interleaved lines (~cN.f1 / +cN.f2 per clip) still group
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-2] /v/a.mp4[2-4] /v/a.mp4[4-6] /v/a.mp4[6-8] /v/a.mp4[8-10]");
    let log = ok(&mut p, "color V1 cinematic");
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[1].starts_with("+c1..c5.f"), "{log:?}");
}

#[test]
fn abbreviations_get_suggestions() {
    let mut p = proj();
    let e = err(&mut p, "text 'Ship it' at=0 dur=2 enter=type");
    assert!(e.contains("'typewriter'"), "{e}");
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4");
    let e = err(&mut p, "anim c1 punchin at=1");
    assert!(e.contains("'zoomPunchIn'"), "{e}");
}

#[test]
fn media_tags_notes_selectors_and_unimport() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4 /v/b.mp4 /v/c.mp4 /v/song.mp3 /v/logo.png tag=day1");
    assert!(p.media.iter().all(|m| m.tags == vec!["day1".to_string()]));
    let log = ok(&mut p, "tag m1..m3 broll\nnote m2 'drone over the beach'\nuntag m3 day1");
    assert!(log[0].contains("tagged broll"), "{log:?}");
    use crate::library::select_media;
    assert_eq!(select_media(&p, "tag:broll").unwrap(), vec!["m1", "m2", "m3"]);
    assert_eq!(select_media(&p, "kind:audio").unwrap(), vec!["m4"]);
    assert_eq!(select_media(&p, "q:beach").unwrap(), vec!["m2"]);
    assert_eq!(select_media(&p, "m2..m4,m1").unwrap(), vec!["m2", "m3", "m4", "m1"]);
    assert!(select_media(&p, "m9").unwrap_err().to_string().contains("unknown media"));
    assert_eq!(p.media(&"m3".to_string()).unwrap().tags, vec!["broll".to_string()]);
    ok(&mut p, "add m1");
    let e = err(&mut p, "unimport m1");
    assert!(e.contains("add `force`"), "{e}");
    ok(&mut p, "unimport m1 force");
    assert!(p.media("m1").is_none());
    assert!(p.main_comp().unwrap().items().next().is_none());
    ok(&mut p, "relink m2 /v/other.mp4");
    let m2 = p.media("m2").unwrap();
    assert_eq!((m2.path.as_str(), m2.note.as_str()), ("/v/other.mp4", "drone over the beach"));
    // generated media (AI voice) is imported, noted and placed in one script
    ok(&mut p, "import /a/voice.wav tag=voice as='Narrator: hello'\nnote $ 'AI voice: hello there'\nadd /a/voice.wav at=2");
    let v = p.media.iter().find(|m| m.path == "/a/voice.wav").unwrap();
    assert_eq!((v.name.as_str(), v.note.as_str(), v.tags.clone()), ("Narrator: hello", "AI voice: hello there", vec!["voice".to_string()]));
}

#[test]
fn library_formatting() {
    use crate::library::fmt_dur;
    assert_eq!(fmt_dur(12.34), "12.3s");
    assert_eq!(fmt_dur(222.0), "3:42");
    assert_eq!(fmt_dur(3723.0), "1:02:03");
}

// ---------------------------------------------------------------- Premiere / AE tools

/// The mock environment plus an open editor window (selection, playhead).
struct WithUi(super::exec::Ui);

impl Env for WithUi {
    fn probe(&self, path: &str) -> Result<Media> {
        Mock.probe(path)
    }
    fn analyze(&self, p: &Project, m: &str, kind: &str, o: &BTreeMap<String, String>) -> Result<serde_json::Value> {
        Mock.analyze(p, m, kind, o)
    }
    fn ui(&self) -> super::exec::Ui {
        self.0.clone()
    }
}

fn v1(p: &Project) -> Vec<(String, f64, f64, f64)> {
    p.main_comp().unwrap().track("V1").unwrap().items.iter().map(|i| (i.id.clone(), i.start, i.dur, i.src_in)).collect()
}

#[test]
fn rolling_edit_moves_the_cut_between_two_clips() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[10-15]");
    ok(&mut p, "roll c1 +1");
    assert_eq!(v1(&p), vec![("c1".into(), 0.0, 6.0, 0.0), ("c2".into(), 6.0, 4.0, 11.0)]);
    ok(&mut p, "roll c1 to=3");
    assert_eq!(v1(&p), vec![("c1".into(), 0.0, 3.0, 0.0), ("c2".into(), 3.0, 7.0, 8.0)]);
    assert!(err(&mut p, "roll c1 -2.99").contains("less than a frame"));
    assert!(err(&mut p, "roll c2 +1").contains("no clip right after"));
    // the incoming clip needs media before its in-point to roll earlier
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[0-5]");
    assert!(err(&mut p, "roll c1 -1").contains("handle"));
}

#[test]
fn lift_leaves_a_gap_and_extract_closes_it() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-10]\nadd /a/music.mp3 A1 at=0 dur=10");
    ok(&mut p, "lift 2 4 tracks=V1");
    let v = v1(&p);
    assert_eq!(v.len(), 2);
    assert_eq!((v[0].1, v[0].2), (0.0, 2.0));
    assert_eq!((v[1].1, v[1].2, v[1].3), (4.0, 6.0, 4.0));
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-10]\nadd /a/music.mp3 A1 at=0 dur=10\nworkarea 2 4\nextract");
    let v = v1(&p);
    assert_eq!((v[1].1, v[1].2, v[1].3), (2.0, 6.0, 4.0));
    let a1 = &p.main_comp().unwrap().track("A1").unwrap().items;
    assert_eq!(a1.iter().map(|i| i.dur).sum::<f64>(), 8.0);
    assert!(err(&mut proj(), "lift").contains("needs a range"));
}

#[test]
fn swap_rearranges_adjacent_clips_and_trades_others() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-2] /v/b.mp4[0-5] /v/c.mp4[0-3]");
    ok(&mut p, "tr c1 c2 dissolve 0.5");
    ok(&mut p, "swap c1 c2");
    let v = v1(&p);
    assert_eq!(v.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(), vec![("c2", 0.0), ("c1", 5.0), ("c3", 7.0)]);
    assert_eq!(p.item("c2").unwrap().tout.as_ref().unwrap().kind, "dissolve");
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4 dur=2\nadd /v/b.mp4 V2 at=4 dur=2");
    ok(&mut p, "swap c1 c2");
    let (_, t1, _) = p.locate("c1").unwrap();
    assert_eq!((p.comps[0].tracks[t1].id.as_str(), p.item("c1").unwrap().start), ("V2", 4.0));
}

#[test]
fn moving_a_parent_keeps_its_children() {
    let mut p = proj();
    ok(&mut p, "null at=0 dur=5 as=ctrl\ntext 'Hi' at=0 dur=5 as=hi\nparent hi ctrl\nmove ctrl at=1\nset ctrl start=2");
    assert_eq!(p.item("hi").unwrap().parent.as_deref(), Some(p.item("ctrl").unwrap().id.as_str()));
    assert_eq!(p.item("ctrl").unwrap().kind, ItemKind::Null);
}

#[test]
fn paste_attributes_copies_looks_and_motion() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-2] /v/b.mp4[0-2] /v/c.mp4[0-2]");
    ok(&mut p, "color c1 cinematic\nset c1 scale=1.2 opacity=80%\nfx c1 blur radius=4\nfx c2 blur radius=9");
    let log = ok(&mut p, "paste c1 c2,c3");
    assert!(log.iter().any(|l| l.starts_with("~c2 pasted transform,opacity,fx")), "{log:?}");
    let c2 = p.item("c2").unwrap();
    assert_eq!(c2.props["scale"].v.vec(), (1.2, 1.2));
    assert_eq!(c2.fx.iter().filter(|e| e.kind == "blur").count(), 1, "same-kind effects are replaced");
    assert!(c2.fx.iter().any(|e| e.kind == "lumetri"));
    ok(&mut p, "paste c1 c3 color stack");
    assert_eq!(p.item("c3").unwrap().fx.iter().filter(|e| e.kind == "lumetri").count(), 2);
    assert!(err(&mut p, "paste c1 c2 wobble").contains("unknown attribute"));
}

#[test]
fn stagger_and_sequence_layers() {
    let mut p = proj();
    ok(&mut p, "text 'A' at=0 dur=2 V2\ntext 'B' at=0 dur=2 V3\ntext 'C' at=0 dur=2 V4");
    ok(&mut p, "stagger t1,t2,t3 by=0.25");
    let starts: Vec<f64> = ["t1", "t2", "t3"].iter().map(|i| p.item(i).unwrap().start).collect();
    assert_eq!(starts, vec![0.0, 0.25, 0.5]);
    ok(&mut p, "stagger t1..t3 seq overlap=0.5 from=1");
    let starts: Vec<f64> = ["t1", "t2", "t3"].iter().map(|i| p.item(i).unwrap().start).collect();
    assert_eq!(starts, vec![1.0, 2.5, 4.0]);
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-2] /v/b.mp4[0-2]");
    assert!(err(&mut p, "stagger c1,c2 by=1").contains("separate tracks"));
}

#[test]
fn align_and_distribute_use_the_rendered_box() {
    let mut p = proj();
    ok(&mut p, "solid #f00 w=200 h=100 pos=500,500 at=0 dur=3 as=a\nsolid #0f0 w=200 h=100 pos=900,300 at=0 dur=3 as=b\nsolid #00f w=200 h=100 pos=1500,700 at=0 dur=3 as=c");
    ok(&mut p, "align a left top");
    assert_eq!(p.item("a").unwrap().props["pos"].v.vec(), (100.0, 50.0));
    ok(&mut p, "align b right margin=40 to=comp");
    assert_eq!(p.item("b").unwrap().props["pos"].v.vec().0, 1920.0 - 40.0 - 100.0);
    ok(&mut p, "align a,b,c vcenter to=sel");
    ok(&mut p, "distribute a,b,c h");
    // sorted left to right a (100), c (1500), b (1780): c moves halfway
    let xs: Vec<f64> = ["a", "b", "c"].iter().map(|i| p.item(i).unwrap().props["pos"].v.vec().0).collect();
    assert_eq!(xs, vec![100.0, 1780.0, 940.0]);
    let ys: Vec<f64> = ["a", "b", "c"].iter().map(|i| p.item(i).unwrap().props["pos"].v.vec().1).collect();
    assert!(ys.iter().all(|y| (y - ys[0]).abs() < 1e-6), "{ys:?}");
    // keyframed positions move as a whole (measured at the item start)
    ok(&mut p, "kf c pos 0:100,500 1:300,500\nalign c right");
    let k = &p.item("c").unwrap().props["pos"].k;
    assert_eq!((k[0].v.vec().0, k[1].v.vec().0), (1820.0, 2020.0));
}

#[test]
fn keyframe_assistant() {
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4 dur=4\nkf c1 opacity 0:0 1:1@linear 3:0.5\nkf c1 scale 0:1 2:1.5");
    ok(&mut p, "ease c1 opacity easy");
    let o = &p.item("c1").unwrap().props["opacity"].k;
    assert_eq!(o[0].e.name(), "ease");
    assert_eq!(o[1].e.name(), "ease");
    ok(&mut p, "ease c1 all outBack at=1");
    assert_eq!(p.item("c1").unwrap().props["opacity"].k[1].e.name(), "outBack");
    ok(&mut p, "kf c1 opacity reverse");
    let o = &p.item("c1").unwrap().props["opacity"].k;
    assert_eq!(o.iter().map(|k| (k.t, k.v.num())).collect::<Vec<_>>(), vec![(0.0, 0.5), (2.0, 1.0), (3.0, 0.0)]);
    ok(&mut p, "kf c1 all shift=+0.5");
    assert_eq!(p.item("c1").unwrap().props["scale"].k[0].t, 0.5);
    ok(&mut p, "kf c1 scale stretch=2");
    assert_eq!(p.item("c1").unwrap().props["scale"].k[1].t, 4.5);
    ok(&mut p, "expr c1 rot 'time*90'\nkf c1 rot bake step=0.5");
    let r = &p.item("c1").unwrap().props["rot"];
    assert!(r.x.is_none() && r.k.len() == 9 && (r.k[2].v.num() - 90.0).abs() < 1e-6, "{:?}", r.k);
    ok(&mut p, "kf c1 all clear");
    assert!(!p.item("c1").unwrap().props.values().any(|a| !a.k.is_empty()));
}

#[test]
fn null_and_camera_layers() {
    let mut p = proj();
    let log = ok(&mut p, "text 'A' at=0 dur=5 as=a\nnull children=a as=rig\ncamera move=pushin layers=a zoom=1800");
    assert!(log.iter().any(|l| l.contains(" null V")), "{log:?}");
    let rig = p.item("rig").unwrap().id.clone();
    assert!(rig.starts_with('l'));
    assert_eq!(p.item("a").unwrap().parent.as_deref(), Some(rig.as_str()));
    assert!(p.item("a").unwrap().props["3d"].v.bool());
    let cam = p.main_comp().unwrap().items().find(|i| i.kind == ItemKind::Camera).unwrap();
    assert!(cam.id.starts_with('k'));
    assert_eq!(cam.props["zoom"].v.num(), 1800.0);
    assert_eq!(cam.props["z"].k.len(), 2);
    ok(&mut p, "camera move=orbit amount=40");
    assert!(err(&mut p, "camera move=wobble").contains("unknown camera move"));
    assert!(err(&mut p, "set rig zoom=3").contains("unknown property"));
}

#[test]
fn work_area_markers_and_ripple_trim() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[0-5]\nworkarea 1 3\nmarker add 2 'Hook' color=#f00 dur=1 note='big moment'");
    assert_eq!(p.main_comp().unwrap().work, Some((1.0, 3.0)));
    ok(&mut p, "marker set Hook name=Drop t=2.5\ncomp set work=none");
    let m = &p.main_comp().unwrap().markers[0];
    assert_eq!((m.name.as_str(), m.t, m.dur, m.note.as_str()), ("Drop", 2.5, 1.0, "big moment"));
    assert!(p.main_comp().unwrap().work.is_none());
    // Premiere ripple trim: the head goes, the clip stays put, the rest follows
    ok(&mut p, "trim c1 start=+1 ripple");
    assert_eq!(v1(&p), vec![("c1".into(), 0.0, 4.0, 1.0), ("c2".into(), 4.0, 5.0, 0.0)]);
}

#[test]
fn selectors_selection_and_playhead() {
    let mut p = proj();
    ok(&mut p, "append /v/a.mp4[0-5] /v/b.mp4[0-5] /v/c.mp4[0-5]\ntext 'Hi' at=6 dur=2");
    let log = ok(&mut p, "fx after:5 blur");
    assert!(log.iter().any(|l| l.starts_with("+c2.f1")) && log.iter().any(|l| l.starts_with("+t4.f1")), "{log:?}");
    let log = ok(&mut p, "set V1:at:7 opacity=50%");
    assert_eq!(log, vec!["~c2 opacity=50%"]);
    let log = ok(&mut p, "fx kind:text glow");
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(err(&mut p, "fx kind:blob blur").contains("unknown kind"));
    let ui = super::exec::Ui { selection: vec!["c3".into(), "c1".into()], playhead: Some(6.5), comp: None };
    let o = run(&mut p, &WithUi(ui), "s1", "color sel bw\ntext 'Here' at=playhead dur=1 as=here").unwrap();
    assert!(o.log.iter().any(|l| l.contains("c3")), "{:?}", o.log);
    assert_eq!(p.item("here").unwrap().start, 6.5);
    assert!(err(&mut p, "fx sel blur").contains("nothing is selected"));
    assert!(err(&mut p, "text 'x' at=playhead").contains("editor"));
}

#[test]
fn essential_sound_types() {
    let mut p = proj();
    ok(&mut p, "add /v/talk.mp4\nadd /a/music.mp3 A2 at=0");
    let log = ok(&mut p, "sound c1 dialogue\nsound c2 music");
    assert!(log.iter().any(|l| l.contains("vol=-2dB")), "{log:?}");
    let c1 = p.item("c1").unwrap();
    assert_eq!(c1.afx.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), vec!["voice", "deess"]);
    let a2 = p.main_comp().unwrap().track("A2").unwrap();
    assert_eq!(a2.duck.as_ref().unwrap().by, "V1");
    assert_eq!(p.item("c2").unwrap().props["vol"].v.num(), -10.0);
    ok(&mut p, "sound c1 dialogue amount=0.5");
    assert_eq!(p.item("c1").unwrap().afx.len(), 2, "re-running replaces the chain");
    ok(&mut p, "sound c1 clear");
    assert!(p.item("c1").unwrap().afx.is_empty() && !p.item("c1").unwrap().props.contains_key("vol"));
}

#[test]
fn nudge_moves_scales_and_keys() {
    let mut p = proj();
    ok(&mut p, "solid #fff w=100 h=100 pos=500,500 at=0 dur=4 as=a\nnudge a pos=10,-20 scale=150% rot=15");
    let a = p.item("a").unwrap();
    assert_eq!((a.props["pos"].v.vec(), a.props["scale"].v.vec(), a.props["rot"].v.num()), ((510.0, 480.0), (1.5, 1.5), 15.0));
    // with key: a keyframe at the given time, holding the old value before it
    ok(&mut p, "nudge a pos=100,0 key at=2");
    let k = &p.item("a").unwrap().props["pos"].k;
    assert_eq!(k.iter().map(|k| (k.t, k.v.vec())).collect::<Vec<_>>(), vec![(0.0, (510.0, 480.0)), (2.0, (610.0, 480.0))]);
    // without key, every keyframe moves
    ok(&mut p, "nudge a pos=0,20");
    assert_eq!(p.item("a").unwrap().props["pos"].k[1].v.vec(), (610.0, 500.0));
    assert!(err(&mut p, "nudge a").contains("nudge <ids>"));
}

#[test]
fn move_accepts_mode_overwrite() {
    let mut p = proj();
    ok(&mut p, "solid #f00 at=0 dur=2 as=a\nsolid #0f0 at=2 dur=2 as=b");
    // (the engine runs scripts on a copy; do the same for the failing one)
    assert!(err(&mut p.clone(), "move a by=+0.5").contains("overlaps"));
    ok(&mut p, "move a by=+0.5 mode=overwrite");
    let b = p.item("b").unwrap();
    assert_eq!((p.item("a").unwrap().start, b.start, b.dur), (0.5, 2.5, 1.5));
}

fn items_on(p: &Project, track: &str) -> Vec<Item> {
    p.comps[0].track(track).map(|t| t.items.clone()).unwrap_or_default()
}

#[test]
fn sfx_lands_on_its_moment() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4 /m/song.mp3\nappend m1[0-2] m1[3-5] m1[6-8]\nadd m2 A1 at=0");
    // a whoosh peaks 60% in: placed so the peak sits on the time asked for
    ok(&mut p, "sfx whoosh at=2");
    let w = items_on(&p, "A2");
    assert_eq!(w.len(), 1, "sfx go above the music track");
    assert!((w[0].start - (2.0 - 0.6 * 0.7)).abs() < 1e-9 && (w[0].dur - 0.7).abs() < 1e-9);
    assert_eq!(w[0].props["vol"].v.num(), -10.0);
    assert!(p.media.iter().any(|m| m.tags.contains(&"sfx".to_string()) && m.name == "whoosh 1"));
    // one per cut, each a different variation
    ok(&mut p, "sfx swish on=cuts vol=-14dB");
    let swishes: Vec<Item> = p.comps[0].items().filter(|i| i.name.as_deref() == Some("swish")).cloned().collect();
    assert_eq!(swishes.len(), 2);
    assert_ne!(swishes[0].src, swishes[1].src);
    // a riser ending at 0.5 s can't start before 0: its head is cut instead
    ok(&mut p, "sfx riser at=0.5");
    let r = p.comps[0].items().find(|i| i.name.as_deref() == Some("riser")).unwrap().clone();
    assert_eq!((r.start, r.src_in, r.dur), (0.0, 1.5, 0.5));
    ok(&mut p, "text 'Title' at=3 dur=2\nsfx hit on=titles");
    assert!(p.comps[0].items().any(|i| i.name.as_deref() == Some("hit") && (i.start - 3.0).abs() < 1e-9));
    assert!(err(&mut p, "sfx wosh at=1").contains("Did you mean 'whoosh'"));
}

#[test]
fn speed_ramp_remaps_time() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nadd m1[0-10] at=0");
    ok(&mut p, "speedramp c1 at=2 to=4x dur=1 ramp=0.25");
    let c = p.item("c1").unwrap();
    let r = &c.props["remap"];
    assert!(r.is_animated() && c.props["mute"].v.bool());
    let at = |t: f64| r.keyed(t).num();
    // untouched before the ramp; after it, (1 - 0.25) * (4 - 1) = 2.25 s of extra source
    assert!((at(1.0) - 1.0).abs() < 1e-6 && (at(2.0) - 2.0).abs() < 1e-6);
    assert!((at(3.0) - 5.25).abs() < 0.01, "{}", at(3.0));
    assert!((at(10.0) - 12.25).abs() < 0.01);
    assert_eq!(c.dur, 10.0, "the clip keeps its place and length");
    // near the end of the source the peak speed is lowered to fit
    let mut q = proj();
    ok(&mut q, "import /v/a.mp4\nadd m1[20-30] at=0");
    let log = ok(&mut q, "speedramp c1 at=4 to=8x dur=2");
    assert!(log.iter().any(|l| l.contains("ramp peaks at")), "{log:?}");
    let end = q.item("c1").unwrap().props["remap"].keyed(10.0).num();
    assert!(end <= 30.0 && end > 29.0, "{end}");
    // slow motion turns on frame blending
    ok(&mut q, "add m1[0-5] at=12\nspeedramp c2 at=13 to=25% dur=2");
    assert_eq!(q.item("c2").unwrap().props["interp"].v.str(), "blend");
    assert!(err(&mut q, "speedramp c2 at=20").contains("inside the clip"));
}

#[test]
fn kf_takes_inline_bezier_eases() {
    let mut p = proj();
    ok(&mut p, "text 'Hi' at=0 dur=5");
    ok(&mut p, "kf t1 pos 0:-300,200@bezier(.2,.9,.1,1) 1.5:640,200@cubic-bezier(.36,0,.66,-.56) 3:900,200");
    ok(&mut p, "kf t1 opacity 0:0 1:100%@bezier(.2,.9,.1,1) 2:50%");
    let t = p.item("t1").unwrap();
    assert_eq!(t.props["pos"].k[0].e, Ease::Bezier(0.2, 0.9, 0.1, 1.0));
    assert_eq!(t.props["pos"].k[1].e, Ease::Bezier(0.36, 0.0, 0.66, -0.56));
    assert_eq!(t.props["opacity"].k[1].e, Ease::Bezier(0.2, 0.9, 0.1, 1.0));
}

#[test]
fn punch_ins_alternate() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-2] m1[3-5] m1[6-8] m1[9-11]\npunchin V1");
    let s = |id: &str| p.item(id).unwrap().props["scale"].v.vec().0;
    assert_eq!([s("c1"), s("c2"), s("c3"), s("c4")], [1.0, 1.12, 1.0, 1.12]);
    // the focus point (centered, a bit above the middle by default) stays put on screen
    let (x, y) = p.item("c2").unwrap().props["pos"].v.vec();
    assert_eq!(x, 960.0);
    assert!((y - (453.6 - (453.6 - 540.0) * 1.12)).abs() < 0.06, "{y}");
    ok(&mut p, "punchin c1..c4 scale=130% every=3 focus=600,400");
    assert_eq!(p.item("c3").unwrap().props["scale"].v.vec().0, 1.3);
    assert_eq!(p.item("c2").unwrap().props["scale"].v.vec().0, 1.0);
}

#[test]
fn j_and_l_cuts() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[2-6] m1[10-14]");
    ok(&mut p, "jcut c2 by=0.5");
    let a2 = p.comps[0].items().find(|i| i.id != "c2" && i.src.as_deref() == Some("m1") && i.start > 3.0 && i.start < 4.0).unwrap().clone();
    assert_eq!((a2.start, a2.dur, a2.src_in), (3.5, 4.5, 9.5));
    assert!(a2.props["fadeIn"].v.num() > 0.0);
    assert!(p.item("c2").unwrap().props["mute"].v.bool(), "picture keeps no audio of its own");
    ok(&mut p, "lcut c1 by=0.75");
    let a1 = p.comps[0].items().find(|i| i.id != "c1" && i.src.as_deref() == Some("m1") && i.start == 0.0 && i.kind == ItemKind::Clip && p.comps[0].tracks.iter().any(|t| t.kind == TrackKind::Audio && t.items.iter().any(|x| x.id == i.id))).unwrap().clone();
    assert_eq!(a1.dur, 4.75);
    // running it again reuses the detached audio
    ok(&mut p, "jcut c2 by=0.25");
    let n_audio = p.comps[0].tracks.iter().filter(|t| t.kind == TrackKind::Audio).map(|t| t.items.len()).sum::<usize>();
    assert_eq!(n_audio, 2);
    assert!(err(&mut p, "jcut c1").contains("nothing before it"));
}

#[test]
fn brand_kit_sets_defaults() {
    let mut p = proj();
    ok(&mut p, "brand bold accent=#ff2d55");
    assert_eq!(p.brand.accent.as_deref(), Some("#ff2d55"));
    assert_eq!(p.brand.weight.as_deref(), Some("black"));
    ok(&mut p, "text 'Hello' as=h\ntext 'Small' style=caption as=sm\ntext 'Red' color=#ff0000 as=r\nshape rect w=100 h=50 as=bx");
    let h = p.item("h").unwrap();
    assert_eq!(h.props["font"].v.str(), "Inter");
    assert_eq!(h.props["weight"].v.str(), "900");
    assert_eq!(p.item("r").unwrap().props["color"].v.str(), "#ff0000", "what was asked beats the brand");
    assert_ne!(p.item("sm").unwrap().props.get("weight").map(|w| w.v.str()), Some("black".into()), "captions keep their weight");
    assert_eq!(p.item("bx").unwrap().shapes[0].props["fill"].v.str(), "#ff2d55");
    // templates take the accent
    ok(&mut p, "title lowerthird text='Jane Doe' sub='Founder' at=1");
    let inner = p.comps.last().unwrap();
    assert!(inner.items().any(|i| i.props.values().chain(i.shapes.iter().flat_map(|s| s.props.values())).any(|v| v.v.str() == "#ff2d55")));
    assert!(outline::timeline(&p, "s1", "s1", 0).contains("brand font=Inter"));
    ok(&mut p, "brand clear");
    assert!(p.brand.is_empty());
    assert!(err(&mut p, "brand size=3").contains("unknown brand field"));
}

#[test]
fn pro_looks_exist() {
    let mut p = proj();
    ok(&mut p, "solid #808080 at=0 dur=2 as=s");
    for look in ["kodak", "fuji", "bleach", "commercial", "night", "pastel", "desert", "documentary", "musicvideo"] {
        ok(&mut p, &format!("color s none\ncolor s {look}"));
    }
}

#[test]
fn pro_entrances() {
    let mut p = proj();
    ok(&mut p, "text 'BOOM' at=0 dur=3 as=t\nanim t slamIn\ntext 'Line' at=0 dur=3 as=w\nanim w wipeInLeft,wipeOutRight\nshape rect w=200 h=20 as=r\nanim r whipInLeft\ntext 'ERR' as=g\nanim g glitchIn");
    let t = p.item("t").unwrap();
    assert_eq!(t.props["scale"].k[0].v.vec(), (2.4, 2.4));
    assert!(t.props["pos"].x.is_some(), "landing shake");
    let w = p.item("w").unwrap();
    let wipes: Vec<&Effect> = w.fx.iter().filter(|e| e.kind == "linearwipe").collect();
    assert_eq!(wipes.len(), 2);
    // in: reveals from the left (hidden side shrinks to the right); out: hides from the right first
    assert_eq!((wipes[0].props["angle"].v.num(), wipes[1].props["angle"].v.num()), (270.0, 270.0));
    assert_eq!(wipes[0].props["completion"].k[0].v.num(), 100.0);
    let r = p.item("r").unwrap();
    assert!(r.props["mblur"].v.bool() && r.props["pos"].k[0].v.vec().0 < 0.0);
    assert!(p.item("g").unwrap().fx.iter().any(|e| e.kind == "glitch"));
}

#[test]
fn track_end_as_a_time() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4 /m/song.mp3\nappend m1[0-4] m1[6-9]\nadd m2 A2 at=0 dur=V1.end");
    let song = p.comps[0].items().find(|i| i.src.as_deref() == Some("m2")).unwrap();
    assert_eq!(song.dur, 7.0);
}

#[test]
fn track_and_master_audio_effects_are_editable() {
    let mut p = proj();
    ok(&mut p, "import /m/song.mp3\nadd m1 A1 at=0 dur=10\nafx A1 eq\nafx A1 compressor\nafx master limiter");
    let a1 = |p: &Project| p.comps[0].track("A1").unwrap().afx.clone();
    assert_eq!(a1(&p).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["a1", "a2"]);
    let log = ok(&mut p, "afx A1.a2 off\nafx A1.a1 del");
    assert!(log.iter().any(|l| l == "-A1.a1"), "{log:?}");
    assert_eq!(a1(&p).len(), 1);
    assert!(!a1(&p)[0].on);
    // a later add never reuses a deleted id
    ok(&mut p, "afx A1 gain\nafx A1.a3 up");
    assert_eq!(a1(&p).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["a3", "a2"]);
    let gain = schema_param("gain");
    ok(&mut p, &format!("afx A1.a3 {gain}=4"));
    assert_eq!(a1(&p)[0].props[gain].v.num(), 4.0);
    ok(&mut p, "afx master.a1 off");
    assert!(!p.comps[0].master.afx[0].on);
    let e = err(&mut p, "afx A1.a9 del");
    assert!(e.contains("has no audio effect a9") && e.contains("A1.a3"), "{e}");
    let e = err(&mut p, "afx A1.a3 nosuchparam=1");
    assert!(e.contains("nosuchparam"), "{e}");
}

/// The first parameter of the `gain` audio effect (whatever it is called).
fn schema_param(effect: &str) -> &'static str {
    crate::model::schema::audio_effect(effect).unwrap().params[0].name
}

#[test]
fn a_new_look_replaces_the_previous_one_but_keeps_manual_changes() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\ncolor c1 cinematic\ncolor c1 exposure=0.4 contrast=5");
    let fx = |p: &Project| p.item("c1").unwrap().fx.clone();
    assert!(fx(&p).iter().any(|e| e.kind == "vignette"), "cinematic adds a vignette");
    ok(&mut p, "color c1 bw");
    let f = fx(&p);
    let lum = f.iter().find(|e| e.kind == "lumetri").unwrap();
    // cinematic's untouched tints and vignette are gone, the hand-set values stay
    assert!(!lum.props.contains_key("stint") && !lum.props.contains_key("htint"), "{:?}", lum.props.keys());
    assert!(!f.iter().any(|e| e.kind == "vignette"));
    assert_eq!(lum.props["exposure"].v.num(), 0.4);
    assert_eq!(lum.props["sat"].v.num(), 0.0);
    assert_eq!(lum.props["contrast"].v.num(), 18.0, "the new look sets contrast");
    assert_eq!(lum.props["look"].v.str(), "bw");
    // re-applying is idempotent; reset clears the look and its extras
    ok(&mut p, "color c1 noir\ncolor c1 noir");
    assert_eq!(fx(&p).iter().filter(|e| e.kind == "vignette").count(), 1);
    ok(&mut p, "color c1 none");
    assert!(fx(&p).is_empty(), "{:?}", fx(&p));
}

#[test]
fn editing_a_missing_effect_is_an_error_not_a_crash() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\nfx c1 blur");
    for line in ["fx c1.f9 up", "fx c1.f9 radius=3", "fx c1.f9 off", "fx c1.f9 del", "afx c1.a4 down"] {
        let e = err(&mut p, line);
        assert!(e.contains("has no"), "{line}: {e}");
    }
    assert!(err(&mut p, "fx c1.f9 up").contains("c1.f1 blur"), "names what is there");
}

#[test]
fn bus_effect_ids_are_never_reused() {
    let mut p = proj();
    ok(&mut p, "import /m/song.mp3\nadd m1 A1 at=0\nafx A1 eq\nafx A1 compressor\nafx A1.a2 del\nafx A1 gain");
    let ids: Vec<String> = p.comps[0].track("A1").unwrap().afx.iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids, vec!["a1", "a3"]);
    ok(&mut p, "afx A1 clear\nafx A1 eq");
    assert_eq!(p.comps[0].track("A1").unwrap().afx[0].id, "a4");
    ok(&mut p, "afx master eq\nafx master.a1 del\nafx master eq");
    assert_eq!(p.comps[0].master.afx[0].id, "a2");
}

#[test]
fn a_look_only_takes_back_what_it_added() {
    let mut p = proj();
    // the user's own vignette and grain match musicvideo's values exactly
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\nfx c1 vignette amount=0.4\nfx c1 noise amount=0.04\ncolor c1 musicvideo");
    ok(&mut p, "color c1 none");
    let kinds: Vec<String> = p.item("c1").unwrap().fx.iter().map(|e| e.kind.clone()).collect();
    assert_eq!(kinds, vec!["vignette", "noise"], "the user's effects stay");
    // a hand-made value equal to the look's stays when the look changes
    ok(&mut p, "fx c1 clear\ncolor c1 sat=0\ncolor c1 bw\ncolor c1 warm");
    let lum = p.item("c1").unwrap().fx.iter().find(|e| e.kind == "lumetri").unwrap().clone();
    assert_eq!(lum.props["sat"].v.num(), 0.0);
    assert!(!lum.props.contains_key("contrast"), "bw's own contrast went with it");
    // internal bookkeeping doesn't show in the AI's views
    let view = super::outline::item_detail(&p, p.item("c1").unwrap());
    assert!(!view.contains("_look"), "{view}");
}

// ---------------------------------------------------------------- masks, tracking, nodes, camera tracking

#[test]
fn masks_and_effects_count_their_own_ids() {
    // a script can name the mask it just made, whatever effects came first
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\ncolor c1 exposure=0.2\nfx c1 blur\nmask c1 ellipse window\nfx c1 sharpen mask=m1");
    let it = p.item("c1").unwrap();
    assert_eq!(it.masks[0].id, "m1");
    assert_eq!(it.fx.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["f1", "f2", "f3"]);
    // Resolve window names
    ok(&mut p, "mask c1 circle window\nmask c1 linear w=.5 h=.2 window");
    let kinds: Vec<&str> = p.item("c1").unwrap().masks.iter().map(|m| m.kind.as_str()).collect();
    assert_eq!(kinds, vec!["ellipse", "ellipse", "rect"]);
}

#[test]
fn shape_masks_become_paths_and_vertices_convert() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\nmask c1 rect x=.5 y=.5 w=.2 h=.2 window\nmask c1.m1 topath");
    let m = p.item("c1").unwrap().masks[0].clone();
    assert_eq!(m.kind, "path");
    let d = m.props["d"].v.str();
    let v = crate::render::shapes::path_vertices(&d);
    assert_eq!(v.len(), 4, "{d}");
    assert!((v[0].0 - 0.4).abs() < 1e-3 && (v[0].1 - 0.4).abs() < 1e-3, "{v:?}");
    ok(&mut p, "mask c1.m1 pt 3 first\nmask c1.m1 pt 2 smooth");
    let d2 = p.item("c1").unwrap().masks[0].props["d"].v.str();
    let v2 = crate::render::shapes::path_vertices(&d2);
    assert_eq!(v2.len(), 4);
    assert!((v2[0].0 - 0.6).abs() < 1e-3 && (v2[0].1 - 0.6).abs() < 1e-3, "vertex 3 is first: {v2:?}");
    assert!(d2.contains('C'), "a smooth vertex has curved segments: {d2}");
    assert!(err(&mut p, "mask c1 hsl window\nmask c1.m2 topath").contains("only shape masks"));
}

#[test]
fn perspective_mask_tracking_keys_the_path() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\nmask c1 rect x=.5 y=.5 w=.2 h=.2 window\ntrack c1.m1 mode=perspective");
    let m = p.item("c1").unwrap().masks[0].clone();
    assert_eq!(m.kind, "path");
    let d = &m.props["d"];
    assert!(d.k.len() >= 2, "keyed path");
    let last = crate::render::shapes::path_vertices(&d.k.last().unwrap().v.str());
    assert!((last[0].0 - 0.42).abs() < 1e-3 && (last[0].1 - 0.41).abs() < 1e-3, "{last:?}");
    // the weak last frame is remembered for check
    assert!(!m.props["trackLost"].v.str().is_empty());
    // rotation (planar) writes placement, not the path
    ok(&mut p, "mask c1 ellipse x=.3 y=.3 w=.1 h=.1 window\ntrack c1.m2 mode=rotation");
    let m2 = p.item("c1").unwrap().masks[1].clone();
    assert_eq!(m2.kind, "ellipse");
    assert!(m2.props["offset"].is_animated() && m2.props["trot"].is_animated() && !m2.props.contains_key("scale"));
}

#[test]
fn planar_corner_pin_and_rotating_null() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4 /v/b.mp4\nappend m1[0-5]\nadd m2 V2 at=0 dur=5\ntrack c1 corners='.4,.4 .6,.4 .6,.6 .4,.6' to=cornerpin on=c2");
    let pin = p.item("c2").unwrap().fx.iter().find(|e| e.kind == "cornerpin").unwrap().clone();
    let tl = &pin.props["tl"];
    assert!(tl.is_animated());
    // fractions through the clip's on-screen box (1920x1080 comp): .4,.4 -> 768,432, then +0.02 x
    let (x, y) = tl.k.last().unwrap().v.vec();
    assert!((x - (0.42 * 1920.0)).abs() < 0.5 && (y - (0.41 * 1080.0)).abs() < 0.5, "{x},{y}");
    let log = ok(&mut p, "track c1 region=.5,.5,.2,.2 to=null mode=similarity");
    assert!(log.iter().any(|l| l.contains("similarity")), "{log:?}");
    let null = p.comps[0].items().find(|i| i.kind == ItemKind::Null).unwrap();
    assert!(null.props["pos"].is_animated() && null.props.contains_key("rot") && null.props.contains_key("scale"));
}

#[test]
fn node_editor_builds_a_resolve_graph() {
    let mut p = proj();
    ok(
        &mut p,
        "import /v/a.mp4
append m1[0-5]
node c1 add name=Balance
node c1 1 primaries gainR=1.05
node c1 1 curves luma='0,0 .5,.55 1,1'
node c1 add parallel
node c1 2 qualify hsl hue=25
node c1 2 window add circle x=.5 y=.4 w=.3 h=.4
node c1 2 huecurves hueSat='.07,-.2'
node c1 add layer composite=softlight
node c1 3 mix=0.5
node c1 add outside after=2",
    );
    let it = p.item("c1").unwrap().clone();
    let nodes = super::nodes::nodes(&it);
    assert_eq!(nodes.len(), 4, "{:?}", super::nodes::describe(&it));
    // node 1: two tools sharing one label
    assert_eq!(nodes[0].fx.len(), 2);
    assert_eq!(nodes[0].label.as_deref(), Some("Balance"));
    // node 2: parallel, keyed by window * qualifier, on every tool
    let n2: Vec<&Effect> = nodes[1].fx.iter().map(|&i| &it.fx[i]).collect();
    assert!(n2.iter().all(|e| e.props["parallel"].v.bool() && e.props["mask"].v.str() == "m2*m1"), "{:?}", super::nodes::describe(&it));
    // the outside node went in right after node 2 with the inverse key; the layer node is now 4
    assert_eq!(it.fx[nodes[2].fx[0]].props["mask"].v.str(), "-(m2*m1)");
    assert!(it.fx[nodes[3].fx[0]].props["layer"].v.bool());
    assert_eq!(it.fx[nodes[3].fx[0]].props["mix"].v.num(), 0.5);
    assert_eq!(it.fx[nodes[3].fx[0]].props["composite"].v.str(), "softlight");
    let view = crate::mcp::docs::grade_view(&p, Some("c1"));
    assert!(view.contains("1 Balance") && view.contains("(parallel)") && view.contains("(layer softlight)"), "{view}");
    // node edits
    ok(&mut p, "node c1 1 off\nnode c1 1 on\nnode c1 4 up\nnode c1 2 reset");
    assert!(err(&mut p, "node c1 9 primaries").contains("node(s)"));
    assert!(err(&mut p, "node c1 1 transform").contains("can't go in a node"));
}

#[test]
fn camera_solve_keys_a_camera_and_places_layers_on_points() {
    let mut p = proj();
    let log = ok(&mut p, "import /v/a.mp4\nappend m1[0-5]\ncamtrack c1");
    assert!(log.iter().any(|l| l.contains("camera solved") && l.contains("4 points")), "{log:?}");
    let cam = p.comps[0].items().find(|i| i.kind == ItemKind::Camera).unwrap().clone();
    // the solve was 960 px wide in a 1920 comp: zoom doubles the focal length
    assert_eq!(cam.props["zoom"].v.num(), 1800.0);
    assert!(!cam.props["aim"].v.bool());
    assert!(cam.props["pos"].is_animated() && cam.props["ry"].is_animated());
    // the reference frame's camera is the comp's default camera
    let (x, y) = cam.props["pos"].k[0].v.vec();
    assert!((x - 960.0).abs() < 1e-6 && (y - 540.0).abs() < 1e-6 && cam.props["z"].k[0].v.num().abs() < 1e-6);
    let log = ok(&mut p, "camtrack c1 attach text 'OPEN' at=p1,p2,p3 size=2");
    assert!(log.iter().any(|l| l.contains("attached to p1,p2,p3")), "{log:?}");
    let txt = p.comps[0].items().find(|i| i.kind == ItemKind::Text).unwrap().clone();
    assert!(txt.props["3d"].v.bool());
    // lying on a floor seen from above: turned about x
    assert!(txt.props["rx"].v.num().abs() > 45.0, "{:?}", txt.props["rx"]);
    let before = txt.props["pos"].v.vec();
    ok(&mut p, "camtrack c1 ground=p1,p2,p3 origin=p1");
    let txt2 = p.item(&txt.id).unwrap();
    assert_ne!(txt2.props["pos"].v.vec(), before, "attached layers move with the new world");
    assert!(p.camsolves.values().next().unwrap().ground.is_some());
    let log = ok(&mut p, "camtrack c1 points n=2");
    assert!(log.iter().any(|l| l.contains("p1 ")), "{log:?}");
    assert!(err(&mut p, "camtrack c1 attach null at=p9").contains("p1..p4"));
    // the same through track
    ok(&mut p, "track c1 to=camera");
    assert_eq!(p.comps[0].items().filter(|i| i.kind == ItemKind::Camera).count(), 1, "re-solving reuses the camera");
}

#[test]
fn layer_comps_stack_new_layers_on_top_and_reorder_them() {
    let mut p = proj();
    ok(&mut p, "comp new 'M' 1920x1080 30 layers\nsolid #000000 at=0 dur=5\ntext 'A' at=0 dur=5\ntext 'B' at=1 dur=2");
    let order = |p: &Project| super::layers::stack(p.comp("M").unwrap()).iter().map(|(_, i)| i.id.clone()).collect::<Vec<_>>();
    assert_eq!(order(&p), vec!["t3", "t2", "o1"], "every new layer on top, on its own track");
    ok(&mut p, "comp use M\nlayer t3 back");
    assert_eq!(order(&p), vec!["t2", "o1", "t3"]);
    ok(&mut p, "comp use M\nlayer t3 up");
    assert_eq!(order(&p), vec!["t2", "t3", "o1"]);
    ok(&mut p, "comp use M\nlayer o1 to=1");
    assert_eq!(order(&p), vec!["o1", "t2", "t3"]);
    // tracks close up in a layer comp: three layers, three tracks
    assert_eq!(p.comp("M").unwrap().vtracks().count(), 3);
    let log = ok(&mut p, "comp use M\nlayer list");
    assert!(log.iter().any(|l| l.starts_with("#1 o1")), "{log:?}");
}

#[test]
fn moving_a_layer_in_a_track_comp_keeps_the_others_in_order() {
    let mut p = proj();
    ok(&mut p, "add /v/a.mp4 V1 at=0 dur=10\ntext 'T' at=1 dur=3\nsolid #fff at=2 dur=2 V3");
    let ids = |p: &Project| super::layers::stack(p.main_comp().unwrap()).iter().map(|(_, i)| i.id.clone()).collect::<Vec<_>>();
    let before = ids(&p);
    assert_eq!(before[0], "o3");
    ok(&mut p, "layer o3 down");
    let after = ids(&p);
    assert_eq!(after, vec![before[1].clone(), "o3".to_string(), before[2].clone()]);
}

#[test]
fn a_locked_layer_refuses_edits_until_unlocked() {
    let mut p = proj();
    ok(&mut p, "text 'Hi' at=0 dur=3\nlayer t1 lock=1");
    let e = err(&mut p, "set t1 size=40");
    assert!(e.contains("locked"), "{e}");
    ok(&mut p, "set t1 lock=0\nset t1 size=40");
}

#[test]
fn solo_and_guide_switches_are_props() {
    let mut p = proj();
    ok(&mut p, "text 'A' at=0 dur=3\ntext 'B' at=0 dur=3\nlayer t1 solo=1 guide=1 preserve=1 effects=0 shy=1");
    let it = p.item("t1").unwrap();
    for k in ["solo", "guide", "preserve", "shy"] {
        assert!(it.props.get(k).is_some_and(|a| a.v.bool()), "{k}");
    }
    assert!(it.props.get("effects").is_some_and(|a| !a.v.bool()));
}

#[test]
fn lights_and_rigs_are_layers() {
    let mut p = proj();
    let log = ok(&mut p, "text 'X' at=0 dur=4 3d=1 extrude=30\nlight rig=studio\nlight type=point intensity=80 as=Bulb");
    let lights: Vec<&Item> = p.main_comp().unwrap().items().filter(|i| i.kind == ItemKind::Light).collect();
    assert_eq!(lights.len(), 4, "{log:?}");
    assert!(lights.iter().any(|l| l.props.get("shadows").is_some_and(|a| a.v.bool())));
    assert!(lights.iter().all(|l| l.id.starts_with('i')));
    let bulb = p.item("Bulb").unwrap();
    assert_eq!(bulb.props.get("type").unwrap().v.str(), "point");
    // a new light sits in front of the layers
    assert!(bulb.props.get("z").unwrap().v.num() < 0.0);
    assert!(err(&mut p, "light rig=disco").contains("unknown light rig"));
}

#[test]
fn warp_stabilizer_keeps_its_analysis_and_settings() {
    let mut p = proj();
    let log = ok(&mut p, "add /v/shaky.mp4 V1 at=0 dur=2\nstabilize c1 smooth=30 method=position");
    let it = p.item("c1").unwrap();
    let e = it.fx.iter().find(|e| e.kind == "warpstab").expect("a warpstab effect");
    let key = e.props.get("key").unwrap().v.str();
    assert!(p.stabs.contains_key(&key), "{key}");
    assert_eq!(p.stabs[&key].sim.len(), 59);
    assert_eq!(e.props.get("method").unwrap().v.str(), "position");
    assert!(log.iter().any(|l| l.contains("warp stabilizer")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("weak tracking")), "{log:?}");
    // new settings reuse the analysis and the effect
    ok(&mut p, "stabilize c1 framing=fill");
    assert_eq!(p.item("c1").unwrap().fx.iter().filter(|e| e.kind == "warpstab").count(), 1);
    ok(&mut p, "stabilize c1 off");
    assert!(p.stabs.is_empty(), "the analysis goes with the last effect using it");
}

#[test]
fn links_write_expressions_that_read_other_layers() {
    let mut p = proj();
    ok(&mut p, "null at=0 dur=5 rot=30 as=ctrl\ntext 'A' at=0 dur=5\nlink t2 rot to=ctrl.rot mult=2\nfx t2 slider value=40\nlink t2 opacity to=f1 mult=0.01");
    let t = p.item("t2").unwrap();
    assert_eq!(t.props.get("rot").unwrap().x.as_deref(), Some("(ctrl.rot)*2"));
    assert!(err(&mut p, "link t2 rot to=nobody.rot").contains("isn't a layer"));
}

#[test]
fn text_range_and_decode_presets_build_animators() {
    let mut p = proj();
    ok(&mut p, "text 'Hello' at=0 dur=4\nanim t1 rangeIn\nanim t1 decode\nanim t1 wiggleChars");
    let kinds: Vec<String> = p.item("t1").unwrap().anims.iter().map(|a| a.kind.clone()).collect();
    assert_eq!(kinds, vec!["range", "decode", "wiggle"]);
    let off = p.item("t1").unwrap().anims[0].props.get("offset").unwrap();
    assert_eq!(off.k.len(), 2, "the selection's offset is keyed");
}

#[test]
fn essential_properties_on_precomp_copies() {
    let mut p = proj();
    ok(&mut p, "comp new 'Card' 800x400 30 dur=4\ntext 'Hello' at=0 dur=4 as=title\nshape rect w=300 h=80 fill=#ff0000 at=0 dur=4 as=bar\nfx title glow\ncomp expose title.text as=Title\ncomp expose bar.s1.fill as=Accent\ncomp expose title.f1.radius as=Glow\ncomp use s1\nadd s2 at=0 as=card1\nadd s2 V2 at=0 as=card2\nset card1 Title='One' Accent=#00ff00\nkf card2 Glow 0:5 2:40");
    let c = p.comp("s2").unwrap();
    assert_eq!(c.exposed.len(), 3);
    assert_eq!(c.exposed[1].sub.as_deref(), Some("s1"));
    let one = p.item("card1").unwrap();
    assert_eq!(one.props["@Title"].v.str(), "One");
    assert!(one.props.contains_key("@Accent"));
    assert_eq!(p.item("card2").unwrap().props["@Glow"].k.len(), 2);
    let log = ok(&mut p, "comp props s2\ncomp list\ncomp tree");
    assert!(log.iter().any(|l| l.contains("Title = ")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("nested in s1")), "{log:?}");
    assert!(err(&mut p, "comp expose s2 title.text as=Again").contains("already exposed"));
    assert!(err(&mut p, "comp expose s2 title.nope as=X").contains("unknown property"));
    assert!(err(&mut p, "set card1 Nope=1").contains("Nope"));
    // the precomp switches
    ok(&mut p, "set card1 collapse=1 reverse=1 hold=1 fps=12");
    ok(&mut p, "comp unexpose s2 Glow");
    assert_eq!(p.comp("s2").unwrap().exposed.len(), 2);
}

#[test]
fn precompose_options_and_comp_tools() {
    let mut p = proj();
    ok(&mut p, "import /v/a.mp4\nadd m1[2-8] at=1 as=shot\nfx shot blur radius=4\nprecomp shot leave");
    let it = p.item("shot").unwrap();
    assert_eq!(it.kind, ItemKind::Comp);
    assert_eq!(it.fx.len(), 1, "the blur stays on the precomp layer");
    assert_eq!((it.start, it.dur, it.src_in), (1.0, 6.0, 2.0));
    let inner = p.comp(it.src.as_deref().unwrap()).unwrap();
    assert_eq!((inner.w, inner.h, inner.dur), (1920, 1080, Some(30.0)));
    assert_eq!(inner.items().next().unwrap().start, 0.0);
    // full keeps the comp's length and the layer's time
    ok(&mut p, "text 'A' V3 at=2 dur=1 as=word\nprecomp word full name=Full");
    let full = p.comp("Full").unwrap();
    assert_eq!(full.dur, Some(7.0));
    assert_eq!(full.items().next().unwrap().start, 2.0);
    // trim to the work area, open a precomp's source
    ok(&mut p, "comp new 'X' 640x360 30\nsolid #ffffff at=0 dur=10 as=sq\nworkarea 2 6\ncomp trim");
    let x = p.comp("X").unwrap();
    assert_eq!(x.dur, Some(4.0));
    let sq = p.item("sq").unwrap();
    assert_eq!((sq.start, sq.dur), (0.0, 4.0));
    let log = ok(&mut p, "comp use s1\nadd X V4 at=0 as=nx\ncomp open nx");
    assert!(log.iter().any(|l| l.contains("active comp s")), "{log:?}");
}

#[test]
fn every_vfx_builds() {
    for v in super::vfx::VFX {
        let mut p = proj();
        ok(&mut p, "import /v/a.mp4 /m/song.mp3 /i/logo.png\nadd m1 at=0 dur=6\nadd m2 A1 at=0 dur=4\ntext 'Hi' V2 at=0 dur=6 as=word");
        let hit = matches!(v.group, "hit" | "transition");
        let mut line = format!("vfx {}", v.name);
        match v.needs {
            super::vfx::Needs::Layer => line.push_str(" word"),
            super::vfx::Needs::Optional if v.group == "text" => line.push_str(" text='GO'"),
            _ => {}
        }
        match v.name {
            "visualizer" => line.push_str(" layer=c2 logo=word"),
            "title3d" => line.push_str(" text='GO'"),
            _ => {}
        }
        if hit {
            line.push_str(" at=2");
        }
        let before: usize = p.comps.iter().map(|c| c.items().count()).sum();
        let log = ok(&mut p, &line);
        assert!(log.iter().any(|l| l.starts_with(&format!("vfx {}", v.name))), "{}: {log:?}", v.name);
        let after: usize = p.comps.iter().map(|c| c.items().count()).sum();
        assert!(after > before || p.item("word").is_some_and(|w| !w.fx.is_empty() || w.matte.is_some() || !w.anims.is_empty() || w.props.contains_key("3d")), "{} made nothing", v.name);
        // looks also work on a target layer
        if v.needs == super::vfx::Needs::Optional && v.group == "look" {
            ok(&mut p, &format!("vfx {} c1", v.name));
        }
    }
    let mut p = proj();
    assert!(err(&mut p, "vfx glitch").contains("at="));
    assert!(err(&mut p, "vfx nope at=1").contains("unknown vfx"));
    assert!(err(&mut p, "vfx film wobble=3").contains("wobble"));
}

#[test]
fn audio_to_keyframes_and_spectrum() {
    let mut p = proj();
    ok(&mut p, "import /m/song.mp3\nadd m1 A1 at=0 dur=4\naudiokeys c1 bands=3 as=amp");
    let amp = p.item("amp").unwrap();
    assert_eq!(amp.kind, ItemKind::Null);
    assert_eq!(amp.fx.len(), 6);
    let keys = &amp.fx[3].props["value"].k;
    assert!(keys.len() >= 120, "{}", keys.len());
    let (lo, hi) = keys.iter().fold((f64::MAX, f64::MIN), |(a, b), k| (a.min(k.v.num()), b.max(k.v.num())));
    assert!(hi > lo + 10.0, "the bass slider follows the hits: {lo}..{hi}");
    assert!(p.audio.contains_key("m1"));
    // an effect reading the sound measures it the first time
    let mut q = proj();
    ok(&mut q, "import /m/song.mp3\nadd m1 A1 at=0 dur=4\nsolid #000000 at=0 dur=4 as=viz\nfx viz audiospectrum audio=c1 shape=circle");
    assert!(q.audio.contains_key("m1"));
    let log = ok(&mut q, "import /i/still.png\nsolid #000 at=0 dur=1 as=v2\nfx v2 audiowaveform audio=m2");
    assert!(log.iter().any(|l| l.contains("no sound")), "{log:?}");
}
