//! Renders real frames (graphics only, no FFmpeg needed) through every effect,
//! transition and blend mode, and checks the camera and 3D layer ordering.

use super::comp::{layer_geom, render_frame, RenderCtx};
use super::decode::FrameServer;
use super::ffmpeg::Ff;
use crate::model::project::*;
use crate::model::schema::{self, Engine};
use crate::ops::{self, Env};
use anyhow::{bail, Result};
use resvg::tiny_skia::Pixmap;
use std::collections::BTreeMap;
use std::sync::Arc;

struct NoMedia;

impl Env for NoMedia {
    fn probe(&self, path: &str) -> Result<Media> {
        bail!("no media in render tests ({path})")
    }
    fn analyze(&self, _: &Project, _: &str, _: &str, _: &BTreeMap<String, String>) -> Result<serde_json::Value> {
        bail!("no analysis in render tests")
    }
}

fn project(script: &str) -> Project {
    let mut p = Project::new("t", 640, 360, 30.0);
    if let Err(e) = ops::run(&mut p, &NoMedia, "s1", script) {
        panic!("{e}\n{script}");
    }
    p
}

fn frame(p: &Project, t: f64) -> Pixmap {
    let frames = FrameServer::new(Arc::new(Ff::missing()), false);
    let rc = RenderCtx { p, frames: &frames, draft: true, probe: None };
    render_frame(&rc, &p.main, t, 0.5).unwrap()
}

fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * pm.width() + x) * 4) as usize;
    let d = pm.data();
    [d[i], d[i + 1], d[i + 2], d[i + 3]]
}

fn assert_premul(pm: &Pixmap, what: &str) {
    for (i, p) in pm.data().chunks_exact(4).enumerate() {
        assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "{what}: invalid premultiplied pixel {p:?} at {i}");
    }
}

fn opaque_px(pm: &Pixmap) -> usize {
    pm.data().chunks_exact(4).filter(|p| p[3] > 8).count()
}

const BASE: &str = "comp set bg=none\nsolid #3366cc w=300 h=180 pos=320,180 at=0 dur=2 as=box\ntext 'MoodCut' size=80 color=#ffcc00 at=0 dur=2 as=word";

#[test]
fn every_effect_renders_valid_pixels() {
    for e in schema::EFFECTS.iter().filter(|e| e.engine == Engine::Native && e.name != "lut") {
        for target in ["box", "word"] {
            let extra = if e.params.iter().any(|p| p.name == "completion") { " completion=50" } else { "" };
            let p = project(&format!("{BASE}\nfx {target} {}{extra}\nkf {target} rot 0:0 2:20", e.name));
            for t in [0.1, 1.0] {
                let pm = frame(&p, t);
                assert_premul(&pm, &format!("{} on {target}", e.name));
            }
        }
    }
}

#[test]
fn effect_behaviour() {
    let visible = |s: &str| opaque_px(&frame(&project(&format!("{BASE}\n{s}")), 1.0));
    let base = visible("");
    assert!(base > 1000);
    // effect-based wipes: 0% shows the layer, 100% hides it
    for w in ["linearwipe", "radialwipe", "iriswipe", "blockdissolve", "venetianblinds", "gradientwipe"] {
        assert_eq!(visible(&format!("fx box,word {w} completion=0")), base, "{w} at 0%");
        assert_eq!(visible(&format!("fx box,word {w} completion=100")), 0, "{w} at 100%");
    }
    // a glow or a choke-spread grows the alpha, a choke shrinks it
    assert!(visible("fx word outerglow size=20") > base);
    assert!(visible("fx box choke amount=10") < base);
    assert!(visible("fx box choke amount=-10") > base);
    // the transform effect moves content without losing it
    let one = |s: &str| opaque_px(&frame(&project(&format!("comp set bg=none\nsolid #3366cc w=300 h=180 pos=320,180 at=0 dur=2 as=box\n{s}")), 1.0));
    assert_eq!(one("fx box transform offset=40,0"), one(""));
    assert!(one("fx box transform scale=50%") < one("") / 3);
    // channel mixer mono gives gray
    let pm = frame(&project(&format!("{BASE}\nfx box channelmixer mono=1")), 1.0);
    let c = px(&pm, 100, 50);
    assert!(c[0] == c[1] && c[1] == c[2], "{c:?}");
    // the video limiter keeps levels inside 16-235
    let pm = frame(&project("solid #ffffff at=0 dur=2\nfx $ legalize"), 1.0);
    assert!(px(&pm, 10, 10)[0] <= 236);
    // posterize time holds frames: an animated layer looks the same within one 4 fps step
    let p = project(&format!("{BASE}\nkf box pos 0:100,180 2:540,180\nfx box posterizetime fps=4"));
    assert_eq!(frame(&p, 0.26).data(), frame(&p, 0.45).data());
    assert_ne!(frame(&p, 0.45).data(), frame(&p, 0.55).data());
    // echo leaves trails of earlier frames
    let p = project("comp set bg=none\nsolid #fff w=40 h=40 at=0 dur=2 as=dot\nkf dot pos 0:50,180 2:590,180@linear\nfx dot echo time=0.1 count=4");
    let q = project("comp set bg=none\nsolid #fff w=40 h=40 at=0 dur=2 as=dot\nkf dot pos 0:50,180 2:590,180@linear");
    assert!(opaque_px(&frame(&p, 1.0)) > opaque_px(&frame(&q, 1.0)) * 3);
}

#[test]
fn every_transition_renders() {
    for tr in schema::TRANSITIONS {
        let p = project(&format!("solid #d02040 at=0 dur=2\nsolid #20a0d0 V1 at=2 dur=2\ntr o1 o2 {} 1", tr.name));
        for t in [1.6, 2.0, 2.4] {
            assert_premul(&frame(&p, t), tr.name);
        }
        // the cut is fully A just before the transition starts and fully B after it ends
        let a = px(&frame(&p, 1.4), 160, 90);
        let b = px(&frame(&p, 2.6), 160, 90);
        assert!(a[0] > a[2] && b[2] > b[0], "{}: {a:?} {b:?}", tr.name);
    }
}

#[test]
fn every_blend_mode_renders() {
    for mode in schema::BLEND_MODES {
        let p = project(&format!("solid #808080 at=0 dur=1\nsolid #4080ff w=200 h=200 at=0 dur=1 blend={mode}"));
        assert_premul(&frame(&p, 0.5), mode);
    }
    let center = |mode: &str| px(&frame(&project(&format!("solid #c08040 at=0 dur=1\nsolid #404040 w=200 h=200 at=0 dur=1 blend={mode}")), 0.5), 160, 90);
    assert_eq!(&center("subtract")[..3], &[128, 64, 0]);
    assert_eq!(&center("lineardodge")[..3], &[255, 192, 128]);
    // stencil alpha keeps the layers below only inside the top layer
    let pm = frame(&project("comp set bg=none\nsolid #c08040 at=0 dur=1\nsolid #fff w=100 h=100 at=0 dur=1 blend=stencilalpha"), 0.5);
    assert_eq!(px(&pm, 160, 90)[3], 255);
    assert_eq!(px(&pm, 10, 10)[3], 0);
    let pm = frame(&project("comp set bg=none\nsolid #c08040 at=0 dur=1\nsolid #fff w=100 h=100 at=0 dur=1 blend=silhouettealpha"), 0.5);
    assert_eq!((px(&pm, 160, 90)[3], px(&pm, 10, 10)[3]), (0, 255));
}

#[test]
fn camera_views_3d_layers() {
    // a default camera is the same as no camera
    let plain = project("comp set bg=none\nsolid #fff w=200 h=100 z=300 ry=20 at=0 dur=2");
    let cam = project("comp set bg=none\nsolid #fff w=200 h=100 z=300 ry=20 at=0 dur=2\ncamera");
    assert_eq!(frame(&plain, 1.0).data(), frame(&cam, 1.0).data());
    // 3d=1 layers only move with a camera; a push-in makes them bigger
    let p = project("comp set bg=none\nsolid #fff w=200 h=100 at=0 dur=2 as=card 3d=1\ncamera move=pushin amount=300 ease=linear");
    let c = p.main_comp().unwrap();
    let card = p.item("card").unwrap();
    let ws = [0.0, 1.99].map(|t| {
        let b = layer_geom(&p, c, card, t).unwrap().bbox();
        b.2 - b.0
    });
    let (w0, w1) = (ws[0], ws[1]);
    assert!((w0 - 200.0).abs() < 1.0 && w1 > w0 * 1.15, "{w0} {w1}");
    // a layer behind the camera isn't drawn
    let p = project("comp set bg=none\nsolid #fff at=0 dur=2 z=-1000\ncamera z=0");
    assert_eq!(opaque_px(&frame(&p, 1.0)), 0);
}

#[test]
fn layers_in_3d_sort_by_depth() {
    // the near red card is on the lower track but must cover the far blue one
    let p = project("solid #ff0000 w=300 h=200 z=-200 at=0 dur=1\nsolid #0000ff w=300 h=200 z=300 V2 at=0 dur=1");
    let c = px(&frame(&p, 0.5), 160, 90);
    assert!(c[0] > 200 && c[2] < 40, "{c:?}");
    // 2D layers keep the track order
    let p = project("solid #ff0000 w=300 h=200 at=0 dur=1\nsolid #0000ff w=300 h=200 V2 at=0 dur=1");
    assert!(px(&frame(&p, 0.5), 160, 90)[2] > 200);
}

#[test]
fn layer_geometry_matches_the_render() {
    let p = project("solid #fff w=200 h=100 pos=500,250 at=0 dur=1 as=a\nnull pos=100,0 as=n\nparent a n");
    let c = p.main_comp().unwrap();
    let b = layer_geom(&p, c, p.item("a").unwrap(), 0.5).unwrap().bbox();
    assert_eq!(b, (400.0, 200.0, 600.0, 300.0));
    assert!(layer_geom(&p, c, p.item("n").unwrap(), 0.5).is_none(), "nulls have no picture");
}

#[test]
fn cube_spin_faces_fill_the_frame() {
    for (dir, a_first) in [("left", true), ("right", false), ("up", true), ("down", false)] {
        let p = project(&format!("solid #c03050 at=0 dur=2\nsolid #2070c0 V1 at=2 dur=2\ntr o1 o2 cube 1 dir={dir}"));
        let pm = frame(&p, 2.0);
        let vert = matches!(dir, "up" | "down");
        let (w, h) = (pm.width(), pm.height());
        let at = |f: f32| if vert { px(&pm, w / 2, (h as f32 * f) as u32) } else { px(&pm, (w as f32 * f) as u32, h / 2) };
        let (near, far) = (at(0.2), at(0.8));
        let red = |c: [u8; 4]| c[0] > 150 && c[2] < 120;
        let blue = |c: [u8; 4]| c[2] > 150 && c[0] < 100;
        if a_first {
            assert!(red(near) && blue(far), "{dir}: {near:?} {far:?}");
        } else {
            assert!(blue(near) && red(far), "{dir}: {near:?} {far:?}");
        }
    }
}

#[test]
fn offline_media_shows_red_in_previews_and_stops_exports() {
    let mut p = Project::new("t", 640, 360, 30.0);
    p.media.push(serde_json::from_value(serde_json::json!({"id": "m1", "path": "/nowhere/gone.png", "name": "gone.png", "kind": "image", "w": 640, "h": 360, "has_video": true})).unwrap());
    let mut it = Item::new("c1".into(), ItemKind::Clip, 0.0, 2.0);
    it.src = Some("m1".into());
    p.comps[0].tracks[0].items.push(it);
    p.seq = 1;
    p.mseq = 1;
    // a preview keeps working and shows where the clip is
    let pm = frame(&p, 0.5);
    let [r, g, b, a] = px(&pm, pm.width() / 2, pm.height() / 2);
    assert!(a == 255 && r > 100 && g < 60 && b < 60, "offline red expected, got {:?}", [r, g, b, a]);
    // an export stops and names the clip
    let frames = FrameServer::new(Arc::new(Ff::missing()), false);
    let rc = RenderCtx { p: &p, frames: &frames, draft: false, probe: None };
    let e = format!("{:#}", render_frame(&rc, &p.main, 0.5, 0.5).unwrap_err());
    assert!(e.contains("missing") && e.contains("c1") && e.contains("relink"), "{e}");
}

#[test]
fn window_masks_limit_effects_without_cutting() {
    let full = "comp set bg=none\nsolid #3366cc w=640 h=360 pos=320,180 at=0 dur=2 as=box";
    // a plain mask still cuts the layer
    let cut = frame(&project(&format!("{full}\nmask box ellipse w=0.3 h=0.3\nfx box invert mask=m1")), 1.0);
    assert_eq!(px(&cut, 5, 5)[3], 0, "a plain mask cuts");
    // a window keeps the whole layer and only inverts inside
    let win = frame(&project(&format!("{full}\nmask box ellipse w=0.3 h=0.3 window\nfx box invert mask=m1")), 1.0);
    assert_premul(&win, "window");
    let (w, h) = (win.width(), win.height());
    assert_eq!(px(&win, 5, 5)[3], 255, "a window doesn't cut");
    let (outside, inside) = (px(&win, 5, 5), px(&win, w / 2, h / 2));
    assert!(outside[2] > 150 && inside[2] < 100, "inverted only inside: {outside:?} {inside:?}");
    // an expression: outside the window (-m1) blurs, inside stays sharp
    let p = project(&format!("{full}\nmask box ellipse w=0.3 h=0.3 window\nfx box invert mask=-m1"));
    let neg = frame(&p, 1.0);
    assert!(px(&neg, 5, 5)[2] < 100 && px(&neg, w / 2, h / 2)[2] > 150);
    // mix halves the effect
    let half = frame(&project(&format!("{full}\nfx box invert mix=0.5")), 1.0);
    let c = px(&half, 5, 5);
    assert!((100..156).contains(&c[2]), "mix=0.5 -> {c:?}");
    // non-color effects take windows too
    let blur = frame(&project(&format!("{full}\nmask box rect w=0.2 h=0.2 window\nfx box blur radius=20 mask=m1")), 1.0);
    assert_eq!(px(&blur, 5, 5)[3], 255);
}

#[test]
fn mask_expressions_are_checked_at_edit_time() {
    let base = "solid #3366cc w=640 h=360 pos=320,180 at=0 dur=2 as=box\nmask box ellipse window";
    let mut p = Project::new("t", 640, 360, 30.0);
    assert!(ops::run(&mut p, &NoMedia, "s1", &format!("{base}\nfx box blur radius=4 mask=m1+m2")).is_err());
    let mut p = Project::new("t", 640, 360, 30.0);
    assert!(ops::run(&mut p, &NoMedia, "s1", &format!("{base}\nmask box rect window\nfx box blur radius=4 mask='m1*-m2'")).is_ok());
    let mut p = Project::new("t", 640, 360, 30.0);
    assert!(ops::run(&mut p, &NoMedia, "s1", &format!("{base}\nfx box invert mask='m1+'")).is_err());
}

#[test]
fn qualifier_masks_select_by_color() {
    // a red-to-blue gradient; an hsl window around red inverts only the red end
    let p = project("comp set bg=none
solid #ff0000 color2=#0000ff gradType=linear gradAngle=0 w=640 h=360 pos=320,180 at=0 dur=2 as=g
mask g hsl hue=0 hueRange=40 window
fx g invert mask=m1");
    let pm = frame(&p, 1.0);
    let w = pm.width();
    let (l, r) = (px(&pm, 2, 90), px(&pm, w - 3, 90));
    assert!(l[0] < 80 && l[1] > 170, "red end became cyan: {l:?}");
    assert!(r[2] > 170 && r[0] < 80, "blue end untouched: {r:?}");
}

#[test]
fn path_vertices_can_be_moved_and_keyed() {
    let s = "solid #3366cc w=640 h=360 pos=320,180 at=0 dur=2 as=box\nmask box path d='M0.1,0.1 L0.9,0.1 L0.5,0.9 Z'\nmask box.m1 pt 2 0.8,0.2\nmask box.m1 pt 3 0.5,0.7 at=1";
    let p = project(s);
    let it = p.comps[0].tracks.iter().flat_map(|t| &t.items).find(|i| i.name.as_deref() == Some("box")).unwrap();
    let d = &it.masks[0].props["d"];
    assert_eq!(d.k.len(), 1);
    assert_eq!(d.k[0].v.str(), "M0.1,0.1 L0.8,0.2 L0.5,0.7 Z");
}

#[test]
fn fused_grade_matches_effects_one_by_one() {
    let base = "comp set bg=none\nsolid #c04020 color2=#2040c0 gradType=linear gradAngle=0 w=640 h=360 pos=320,180 at=0 dur=2 as=g";
    let chain = ["lumetri exposure=0.3 contrast=12", "curves master='0,0 0.5,0.6 1,1'", "saturation amount=1.3", "temperature temp=20"];
    // mix just under 1 keeps every effect a pass of its own
    let fused = chain.iter().map(|c| format!("fx g {c}")).collect::<Vec<_>>().join("\n");
    let single = chain.iter().map(|c| format!("fx g {c} mix=0.999")).collect::<Vec<_>>().join("\n");
    let a = frame(&project(&format!("{base}\n{fused}")), 1.0);
    let b = frame(&project(&format!("{base}\n{single}")), 1.0);
    let maxd = a.data().iter().zip(b.data()).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap();
    assert!(maxd <= 6, "fused grade differs by {maxd}");
    // and inside a window
    let fw = frame(&project(&format!("{base}\nmask g ellipse w=0.5 h=0.5 window\n{}", chain.iter().map(|c| format!("fx g {c} mask=m1")).collect::<Vec<_>>().join("\n"))), 1.0);
    assert_premul(&fw, "fused window");
    let (w, h) = (fw.width(), fw.height());
    assert_eq!(px(&fw, 2, 2), px(&frame(&project(base), 1.0), 2, 2), "outside the window is untouched");
    assert_ne!(px(&fw, w / 2, h / 2), px(&frame(&project(base), 1.0), w / 2, h / 2));
}

#[test]
fn lights_light_3d_layers_only() {
    let lit = |s: &str| frame(&project(&format!("comp set bg=none\nsolid #808080 w=400 h=300 3d=1 at=0 dur=2 as=card\n{s}")), 1.0);
    let c0 = px(&lit(""), 160, 90);
    // an ambient light at 50% halves the color
    let c1 = px(&lit("light type=ambient intensity=50 at=0 dur=2"), 160, 90);
    assert!((c1[0] as i32 - c0[0] as i32 / 2).abs() <= 3, "{c0:?} {c1:?}");
    // a narrow spot aimed at the card lights its middle more than near its edge
    let spot = lit("light type=spot cone=40 feather=20 pos=320,180 z=-600 poi=320,180 at=0 dur=2");
    let (mid, edge) = (px(&spot, 160, 90), px(&spot, 70, 50));
    assert!(mid[0] > edge[0] + 20, "{mid:?} {edge:?}");
    assert_premul(&spot, "spot light");
    // 2D layers ignore lights
    let flat = frame(&project("comp set bg=none\nsolid #808080 w=400 h=300 at=0 dur=2\nlight type=ambient intensity=10 at=0 dur=2"), 1.0);
    assert_eq!(px(&flat, 160, 90)[0], 128);
}

#[test]
fn a_card_casts_a_shadow_on_the_wall_behind_it() {
    let wall = "comp set bg=none\nsolid #ffffff w=1200 h=700 z=200 3d=1 at=0 dur=2 as=wall\nlight type=ambient intensity=20 at=0 dur=2\nlight type=point pos=320,180 z=-400 shadows=1 at=0 dur=2";
    let without = frame(&project(wall), 1.0);
    let with = frame(&project(&format!("{wall}\nsolid #ff0000 w=120 h=120 z=-100 3d=1 castShadows=on at=0 dur=2")), 1.0);
    // the card covers 36 px around the center, its shadow on the wall reaches 45 px
    let (a, b) = (px(&without, 201, 90), px(&with, 201, 90));
    assert!(b[1] + 40 < a[1], "lit {a:?}, shadowed {b:?}");
}

#[test]
fn extrusion_shows_the_sides_of_turned_type() {
    let flat = opaque_px(&frame(&project("comp set bg=none\ntext 'MOOD' size=120 3d=1 ry=40 at=0 dur=1"), 0.5));
    let deep = opaque_px(&frame(&project("comp set bg=none\ntext 'MOOD' size=120 3d=1 ry=40 extrude=80 at=0 dur=1"), 0.5));
    assert!(deep > flat, "{flat} {deep}");
}

#[test]
fn text_follows_a_path() {
    let p = project("comp set bg=none\ntext 'ALONG' size=40 onPath='M-200,100 L200,-100' at=0 dur=1 as=t");
    let pm = frame(&p, 0.5);
    assert!(opaque_px(&pm) > 50);
    assert_premul(&pm, "text on a path");
    let b = layer_geom(&p, p.main_comp().unwrap(), p.item("t").unwrap(), 0.5).unwrap().bbox();
    assert!(b.2 - b.0 > 400.0, "the path's box: {b:?}");
}

#[test]
fn particles_are_the_same_every_time_a_frame_renders() {
    let p = project("comp set bg=none\nsolid #000000 at=0 dur=3 as=s\nfx s particles rate=50 paint=replace");
    let a = frame(&p, 1.5);
    assert!(opaque_px(&a) > 20);
    assert_eq!(a.data(), frame(&p, 1.5).data());
}

#[test]
fn preserve_transparency_and_solo_switches() {
    // a full-frame red layer with preserve=1 shows only over the white box below it
    let pm = frame(&project("comp set bg=none\nsolid #ffffff w=100 h=100 at=0 dur=1\nsolid #ff0000 at=0 dur=1 preserve=1"), 0.5);
    assert_eq!(px(&pm, 160, 90), [255, 0, 0, 255]);
    assert_eq!(px(&pm, 10, 10)[3], 0);
    // while one layer is soloed the others don't show
    let pm = frame(&project("comp set bg=none\nsolid #ffffff at=0 dur=1\nsolid #ff0000 w=100 h=100 at=0 dur=1 solo=1"), 0.5);
    assert_eq!(px(&pm, 10, 10)[3], 0);
    assert_eq!(px(&pm, 160, 90), [255, 0, 0, 255]);
}

#[test]
fn collapsed_precomps_draw_past_their_frame_and_take_essential_properties() {
    // a precomp half the frame's size with a square hanging out of its right edge
    let s = "comp set bg=none\ncomp new 'P' 320x180 30 dur=2\ncomp set bg=none\nsolid #ff0000 w=120 h=120 pos=300,90 at=0 dur=2 as=sq\ncomp expose sq.color as=Fill\ncomp use s1\nadd s2 at=0 dur=2 fit=none pos=320,180 as=nest";
    let a = frame(&project(s), 1.0);
    assert_eq!(px(&a, 250, 90)[3], 0, "cropped at the precomp's frame");
    assert!(px(&a, 220, 90)[0] > 200);
    let b = frame(&project(&format!("{s}\nset nest collapse=1")), 1.0);
    assert!(px(&b, 250, 90)[0] > 200, "collapsed: drawn past the precomp's frame {:?}", px(&b, 250, 90));
    assert_premul(&b, "collapsed");
    let c = frame(&project(&format!("{s}\nset nest Fill=#00ff00")), 1.0);
    let g = px(&c, 220, 90);
    assert!(g[1] > 200 && g[0] < 40, "the instance's own color {g:?}");
    // collapsed, a blend mode inside reaches the layers below (difference over white = cyan)
    let d = "comp new 'D' 640x360 30 dur=2\ncomp set bg=none\nsolid #ff0000 w=200 h=200 at=0 dur=2 blend=difference\ncomp use s1\nsolid #ffffff at=0 dur=2\nadd s2 V2 at=0 dur=2 as=nd";
    let flat = px(&frame(&project(d), 1.0), 160, 90);
    let through = px(&frame(&project(&format!("{d}\nset nd collapse=1")), 1.0), 160, 90);
    assert!(flat[0] > 200 && flat[1] < 60, "as one image: red {flat:?}");
    assert!(through[0] < 60 && through[1] > 200, "collapsed: difference over white {through:?}");
}

#[test]
fn effects_read_other_layers_and_sound() {
    // a left-to-right ramp layer (hidden) wipes the box halfway
    let base = "comp set bg=none\nsolid #3366cc w=600 h=300 pos=320,180 at=0 dur=2 as=box\nsolid #000000 color2=#ffffff gradAngle=0 at=0 dur=2 as=ramp\nset ramp off=1";
    let full = opaque_px(&frame(&project(base), 1.0));
    let half = opaque_px(&frame(&project(&format!("{base}\nfx box gradientwipe map=ramp completion=50")), 1.0));
    assert!(half > full / 4 && half < full * 3 / 4, "{half} of {full}");
    // set matte from another layer: only where the ramp is bright
    let sm = frame(&project(&format!("{base}\nfx box setmatte from=ramp channel=luma")), 1.0);
    let strong = sm.data().chunks_exact(4).filter(|p| p[3] > 128).count();
    assert!(strong > full / 4 && strong < full * 3 / 4, "{strong} of {full}");
    // audio spectrum from measured sound
    let mut p = project("comp set bg=none\nsolid #000000 at=0 dur=2 as=viz\nfx viz audiospectrum shape=line start=40,300 end=600,300 height=200 thickness=8");
    let v = crate::ops::tests::mock_audio();
    let d = |k: &str| crate::model::project::b64::decode(v[k].as_str().unwrap());
    p.audio.insert("m9".into(), AudioFeat { fps: 30.0, bands: 32, spec: d("spec"), level: d("level"), wrate: 400.0, wave: d("wave") });
    p.item_mut("viz").unwrap().fx[0].props.insert("audio".into(), crate::model::anim::Anim::new(crate::model::value::Val::S("m9".into())));
    let f = frame(&p, 0.02);
    assert!(opaque_px(&f) > 100, "bars drawn: {}", opaque_px(&f));
    assert_premul(&f, "spectrum");
}

#[test]
fn new_effects_change_the_picture() {
    let base = "comp set bg=none\nsolid #3366cc w=300 h=180 pos=320,180 at=0 dur=2 as=box";
    let b0 = frame(&project(base), 1.0);
    for fx in [
        "liquify strokes='push 320,180 100,0 150'",
        "bendit bend=40",
        "meshwarp moves='1,1:30,-20'",
        "bezierwarp bend=0.2,0",
        "griddler size=40 rotation=30",
        "basic3d swivel=40",
        "shatter at=0.2",
        "pixelpolly at=0.2",
        "scatterize amount=200",
        "twister completion=40",
        "burnfilm burn=50",
        "threads",
        "carddance rotY=60",
        "scribble",
    ] {
        let f = frame(&project(&format!("{base}\nfx box {fx}")), 1.0);
        assert_ne!(f.data(), b0.data(), "{fx} changed nothing");
        assert_premul(&f, fx);
    }
    // content-aware fill paints out a red dot inside a mask
    let s = format!("{base}\nfx box circle radius=40 color=#ff0000\nmask box ellipse x=.5 y=.5 w=.4 h=.6 window\nfx box contentfill area=m1 method=edge");
    let c = px(&frame(&project(&s), 1.0), 160, 90);
    assert!(c[0] < 120 && c[2] > 150, "filled from the blue around it {c:?}");
    // timewarp at 50% shows the layer half way along its move
    let tw = "comp set bg=none\nsolid #ffffff w=40 h=40 at=0 dur=2 as=dot\nkf dot pos 0:50,180@linear 2:590,180";
    let f = frame(&project(&format!("{tw}\nfx dot timewarp speed=50")), 1.0);
    assert!(px(&f, 92, 90)[3] > 200 && px(&f, 160, 90)[3] == 0, "slowed to half speed");
}
