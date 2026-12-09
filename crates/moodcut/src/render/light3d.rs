//! After Effects' 3D renderer, the parts beyond projecting a layer through
//! the camera: layer world matrices with 3D parenting, lights (parallel,
//! spot, point, ambient) with falloff and spot cones, material options
//! (ambient, diffuse, specular, shininess, metal), shadows that 3D layers
//! cast on each other (ray-traced against the casters' alpha, softened by
//! the light's diffusion), and the camera's depth of field.
//!
//! Units are comp px, x right, y down, z into the screen, as in `warp::Cam`.

use super::pixel::{self, IRect, LayerBuf};
use super::warp::Cam;
use rayon::prelude::*;
use resvg::tiny_skia::{Point, Transform};
use std::sync::Arc;

pub type V3 = (f64, f64, f64);
/// Row-major affine 4x4 transform (the last row is 0 0 0 1).
pub type M4 = [[f64; 4]; 4];

pub const M4_ID: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn add(a: V3, b: V3) -> V3 {
    (a.0 + b.0, a.1 + b.1, a.2 + b.2)
}
pub fn sub(a: V3, b: V3) -> V3 {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2)
}
pub fn scale(a: V3, k: f64) -> V3 {
    (a.0 * k, a.1 * k, a.2 * k)
}
pub fn dot(a: V3, b: V3) -> f64 {
    a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}
pub fn cross(a: V3, b: V3) -> V3 {
    (a.1 * b.2 - a.2 * b.1, a.2 * b.0 - a.0 * b.2, a.0 * b.1 - a.1 * b.0)
}
pub fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: V3) -> V3 {
    let l = len(a);
    if l < 1e-12 {
        (0.0, 0.0, 1.0)
    } else {
        scale(a, 1.0 / l)
    }
}

pub fn m4_mul(a: &M4, b: &M4) -> M4 {
    let mut o = [[0.0; 4]; 4];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

pub fn m4_point(m: &M4, p: V3) -> V3 {
    (
        m[0][0] * p.0 + m[0][1] * p.1 + m[0][2] * p.2 + m[0][3],
        m[1][0] * p.0 + m[1][1] * p.1 + m[1][2] * p.2 + m[1][3],
        m[2][0] * p.0 + m[2][1] * p.1 + m[2][2] * p.2 + m[2][3],
    )
}

/// A direction through the matrix (no translation).
pub fn m4_dir(m: &M4, v: V3) -> V3 {
    (m[0][0] * v.0 + m[0][1] * v.1 + m[0][2] * v.2, m[1][0] * v.0 + m[1][1] * v.1 + m[1][2] * v.2, m[2][0] * v.0 + m[2][1] * v.1 + m[2][2] * v.2)
}

pub fn translate4(x: f64, y: f64, z: f64) -> M4 {
    [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]]
}

pub fn scale4(x: f64, y: f64, z: f64) -> M4 {
    [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// Horizontal skew (degrees), as the 2D transform's `from_skew(tan, 0)`.
pub fn skew4(deg: f64) -> M4 {
    let k = deg.to_radians().tan();
    [[1.0, k, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// Rotation X, then Y, then Z (degrees), as `warp::rotate3`.
pub fn rot4(rx: f64, ry: f64, rz: f64) -> M4 {
    let col = |v: V3| super::warp::rotate3(v, rx, ry, rz);
    let (a, b, c) = (col((1.0, 0.0, 0.0)), col((0.0, 1.0, 0.0)), col((0.0, 0.0, 1.0)));
    [[a.0, b.0, c.0, 0.0], [a.1, b.1, c.1, 0.0], [a.2, b.2, c.2, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// A rotation whose x, y, z axes are the given (unit) vectors.
pub fn basis4(x: V3, y: V3, z: V3) -> M4 {
    [[x.0, y.0, z.0, 0.0], [x.1, y.1, z.1, 0.0], [x.2, y.2, z.2, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// True when a transform moves anything out of the z = 0 plane or turns it in depth.
pub fn is_flat(m: &M4) -> bool {
    m[2][0].abs() < 1e-9 && m[2][1].abs() < 1e-9 && m[2][3].abs() < 1e-9 && m[0][2].abs() < 1e-9 && m[1][2].abs() < 1e-9
}

/// A 3D layer's plane: its corners in the world (top-left, top-right, bottom-right, bottom-left).
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub c: [V3; 4],
}

impl Plane {
    pub fn normal(&self) -> V3 {
        unit(cross(sub(self.c[1], self.c[0]), sub(self.c[3], self.c[0])))
    }

    pub fn center(&self) -> V3 {
        let s = self.c.iter().fold((0.0, 0.0, 0.0), |a, p| add(a, *p));
        scale(s, 0.25)
    }

    /// Where the camera ray through comp point (x, y) meets the plane.
    pub fn hit(&self, cam: &Cam, x: f64, y: f64) -> Option<V3> {
        let d = add(add(scale(cam.fwd, cam.zoom), scale(cam.right, x - cam.cw / 2.0)), scale(cam.down, y - cam.ch / 2.0));
        let n = self.normal();
        let den = dot(d, n);
        if den.abs() < 1e-12 {
            return None;
        }
        let s = dot(sub(self.c[0], cam.pos), n) / den;
        (s > 0.0).then(|| add(cam.pos, scale(d, s)))
    }

    /// (u, v) of a point of the plane in its corner parallelogram (0..1 inside).
    pub fn uv(&self, p: V3) -> (f64, f64) {
        let (e1, e2) = (sub(self.c[1], self.c[0]), sub(self.c[3], self.c[0]));
        let d = sub(p, self.c[0]);
        let (a, b, c) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
        let det = a * c - b * b;
        if det.abs() < 1e-12 {
            return (-1.0, -1.0);
        }
        let (r1, r2) = (dot(d, e1), dot(d, e2));
        ((r1 * c - r2 * b) / det, (a * r2 - b * r1) / det)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Parallel,
    Spot,
    Point,
    Ambient,
}

/// A light at one moment.
#[derive(Clone, Debug)]
pub struct Light {
    pub kind: LightKind,
    pub pos: V3,
    /// Unit direction the light shines (spot and parallel: toward its point of interest).
    pub dir: V3,
    pub color: [f32; 3],
    /// 1 = 100%.
    pub intensity: f32,
    /// Half the cone angle (radians) and the feathered share of it.
    pub cone: f64,
    pub feather: f64,
    /// 0 none, 1 smooth, 2 inverse square clamped.
    pub falloff: u8,
    pub radius: f64,
    pub falloff_dist: f64,
    pub shadows: bool,
    pub darkness: f32,
    /// Shadow softness, comp px.
    pub diffusion: f64,
}

impl Light {
    /// Unit vector from `p` to the light, the distance (parallel: infinite) and how much
    /// of the light reaches (cone and falloff).
    fn toward(&self, p: V3) -> Option<(V3, f64, f64)> {
        match self.kind {
            LightKind::Ambient => None,
            LightKind::Parallel => Some((scale(self.dir, -1.0), f64::INFINITY, 1.0)),
            LightKind::Spot | LightKind::Point => {
                let v = sub(self.pos, p);
                let r = len(v).max(1e-6);
                let l = scale(v, 1.0 / r);
                let mut k = match self.falloff {
                    1 => 1.0 - smooth(self.radius, self.radius + self.falloff_dist.max(1e-6), r),
                    2 => (self.radius / r).powi(2).min(1.0),
                    _ => 1.0,
                };
                if self.kind == LightKind::Spot {
                    let ang = dot(scale(l, -1.0), self.dir).clamp(-1.0, 1.0).acos();
                    let inner = self.cone * (1.0 - self.feather);
                    k *= 1.0 - smooth(inner, self.cone.max(inner + 1e-6), ang);
                }
                Some((l, r, k))
            }
        }
    }
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A 3D layer that casts shadows: its plane and its alpha, small, once per light
/// (blurred by that light's diffusion).
pub struct Caster {
    pub id: String,
    pub plane: Plane,
    pub w: usize,
    pub h: usize,
    pub alpha: Vec<Arc<Vec<u8>>>,
    /// Light transmission 0..1 (light passing through).
    pub trans: f32,
}

impl Caster {
    pub fn new(id: String, plane: Plane, tex: &resvg::tiny_skia::Pixmap, trans: f32, lights: &[Light]) -> Caster {
        let (w, h) = (tex.width() as usize, tex.height() as usize);
        let base: Vec<u8> = tex.data().chunks_exact(4).map(|p| p[3]).collect();
        // texture px per comp px along the layer's width
        let k = w as f64 / len(sub(plane.c[1], plane.c[0])).max(1.0);
        let alpha = lights
            .iter()
            .map(|l| {
                let s = (l.diffusion * k / 2.0) as f32;
                if l.shadows && s > 0.3 {
                    let mut a = base.clone();
                    pixel::blur_mask(&mut a, w, h, s);
                    Arc::new(a)
                } else {
                    Arc::new(base.clone())
                }
            })
            .collect();
        Caster { id, plane, w, h, alpha, trans }
    }

    /// Opacity (0..1) where the ray from `p` along `d` (up to `max_s` times d) crosses this caster.
    fn blocks(&self, li: usize, p: V3, d: V3, max_s: f64) -> f32 {
        let n = self.plane.normal();
        let den = dot(d, n);
        if den.abs() < 1e-12 {
            return 0.0;
        }
        let s = dot(sub(self.plane.c[0], p), n) / den;
        if s <= 1e-3 || s >= max_s {
            return 0.0;
        }
        let (u, v) = self.plane.uv(add(p, scale(d, s)));
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return 0.0;
        }
        let a = &self.alpha[li];
        let (x, y) = ((u * self.w as f64).min(self.w as f64 - 1.0) as usize, (v * self.h as f64).min(self.h as f64 - 1.0) as usize);
        a[y * self.w + x] as f32 / 255.0 * (1.0 - self.trans)
    }
}

/// Lights and shadow casters of a comp at one moment.
pub struct Scene {
    pub lights: Vec<Light>,
    pub casters: Vec<Caster>,
}

/// How a layer takes light (After Effects' Material Options).
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub ambient: f32,
    pub diffuse: f32,
    pub specular: f32,
    pub shininess: f32,
    pub metal: f32,
    pub accept_shadows: bool,
}

/// Unpremultiplied 0..1 color of a pixel.
#[inline]
fn straight(px: &[u8]) -> [f32; 4] {
    let a = px[3] as f32 / 255.0;
    if a <= 0.0 {
        return [0.0; 4];
    }
    [px[0] as f32 / 255.0 / a, px[1] as f32 / 255.0 / a, px[2] as f32 / 255.0 / a, a]
}

/// Lights a 3D layer's buffer (output px) in place. `to_comp` maps output px to comp px.
pub fn shade(lb: &mut LayerBuf, plane: &Plane, cam: &Cam, to_comp: Transform, mat: &Material, scene: &Scene, me: &str) {
    let (ox, oy) = (lb.x, lb.y);
    let pm = lb.pm.make_mut();
    let w = pm.width() as usize;
    let base_n = plane.normal();
    let amb: [f32; 3] = scene.lights.iter().filter(|l| l.kind == LightKind::Ambient).fold([0.0; 3], |a, l| [a[0] + l.color[0] * l.intensity, a[1] + l.color[1] * l.intensity, a[2] + l.color[2] * l.intensity]);
    let casters: Vec<&Caster> = scene.casters.iter().filter(|c| c.id != me).collect();
    let exp = 1.0 + mat.shininess as f64 * 2.0;
    pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let px = &mut row[x * 4..x * 4 + 4];
            if px[3] == 0 {
                continue;
            }
            let mut pt = Point::from_xy((x as i32 + ox) as f32 + 0.5, (y as i32 + oy) as f32 + 0.5);
            to_comp.map_point(&mut pt);
            let Some(p) = plane.hit(cam, pt.x as f64, pt.y as f64) else { continue };
            let view = unit(sub(cam.pos, p));
            let n = if dot(base_n, view) < 0.0 { scale(base_n, -1.0) } else { base_n };
            let c = straight(px);
            let mut lit = [amb[0] * mat.ambient, amb[1] * mat.ambient, amb[2] * mat.ambient];
            let mut spec = [0.0f32; 3];
            for (li, l) in scene.lights.iter().enumerate() {
                let Some((dl, dist, reach)) = l.toward(p) else { continue };
                let ndl = dot(n, dl);
                if ndl <= 0.0 || reach <= 1e-4 {
                    continue;
                }
                let mut k = reach as f32 * l.intensity;
                if l.shadows && mat.accept_shadows && !casters.is_empty() {
                    let (d, max_s) = if dist.is_finite() { (sub(l.pos, p), 1.0 - 1e-4) } else { (dl, f64::INFINITY) };
                    let mut pass = 1.0f32;
                    for cs in &casters {
                        pass *= 1.0 - cs.blocks(li, p, d, max_s);
                        if pass <= 0.0 {
                            break;
                        }
                    }
                    k *= 1.0 - l.darkness * (1.0 - pass);
                }
                if k <= 0.0 {
                    continue;
                }
                let d = mat.diffuse * ndl as f32 * k;
                let h = unit(add(dl, view));
                let s = mat.specular * (dot(n, h).max(0.0).powf(exp) as f32) * k;
                for ch in 0..3 {
                    lit[ch] += l.color[ch] * d;
                    let sc = l.color[ch] * (1.0 - mat.metal) + c[ch] * l.color[ch] * mat.metal;
                    spec[ch] += sc * s;
                }
            }
            let a = c[3];
            for ch in 0..3 {
                let v = (c[ch] * lit[ch] + spec[ch]).clamp(0.0, 1.0);
                px[ch] = (v * a * 255.0 + 0.5) as u8;
            }
        }
    });
}

/// Camera depth of field: blurs a 3D layer's buffer by its distance from the
/// focus plane, per pixel when the layer spans a range of depths (a floor).
pub fn defocus(lb: &mut LayerBuf, plane: &Plane, cam: &Cam, to_comp: Transform, out_scale: f32, frame: IRect) {
    let Some((focus, aperture, level)) = cam.dof else { return };
    let focus = focus.max(1.0);
    // blur circle diameter in output px for a distance
    let coc = |d: f64| -> f32 { (level * aperture * cam.zoom * (d - focus).abs() / (d.max(1.0) * focus)) as f32 * out_scale };
    let ds: Vec<f64> = plane.c.iter().map(|p| cam.depth(*p)).collect();
    let cs: Vec<f32> = ds.iter().map(|d| coc(*d)).collect();
    let (lo, hi) = (cs.iter().cloned().fold(f32::INFINITY, f32::min), cs.iter().cloned().fold(0.0f32, f32::max));
    if hi < 0.6 {
        return;
    }
    let margin = (hi * 1.6).ceil() as i32 + 2;
    let r = lb.rect().pad(margin).intersect(&frame.pad(margin));
    lb.expand_to(r.union(&lb.rect()));
    if hi - lo < 1.0 {
        pixel::blur_pixmap(lb.pm.make_mut(), (lo + hi) / 4.0, 0);
        return;
    }
    // a few blur levels, blended per pixel by depth
    let levels = 4usize;
    let sig: Vec<f32> = (0..levels).map(|i| (lo + (hi - lo) * i as f32 / (levels - 1) as f32) / 2.0).collect();
    let src = lb.pm.get().clone();
    let blurred: Vec<resvg::tiny_skia::Pixmap> = sig
        .iter()
        .map(|s| {
            let mut b = src.clone();
            if *s > 0.25 {
                pixel::blur_pixmap(&mut b, *s, 0);
            }
            b
        })
        .collect();
    let (ox, oy) = (lb.x, lb.y);
    let pm = lb.pm.make_mut();
    let w = pm.width() as usize;
    pm.data_mut().par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let mut pt = Point::from_xy((x as i32 + ox) as f32 + 0.5, (y as i32 + oy) as f32 + 0.5);
            to_comp.map_point(&mut pt);
            let c = match plane.hit(cam, pt.x as f64, pt.y as f64) {
                Some(p) => coc(cam.depth(p)),
                None => hi,
            };
            let f = ((c / 2.0 - sig[0]) / (sig[levels - 1] - sig[0]).max(1e-3) * (levels - 1) as f32).clamp(0.0, (levels - 1) as f32);
            let i0 = (f.floor() as usize).min(levels - 2);
            let t = f - i0 as f32;
            let i = (y * w + x) * 4;
            let (a, b) = (&blurred[i0].data()[i..i + 4], &blurred[i0 + 1].data()[i..i + 4]);
            for k in 0..4 {
                row[x * 4 + k] = (a[k] as f32 * (1.0 - t) + b[k] as f32 * t + 0.5) as u8;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rot4_matches_rotate3() {
        let m = rot4(20.0, -35.0, 50.0);
        let p = (3.0, -7.0, 11.0);
        let a = m4_point(&m, p);
        let b = super::super::warp::rotate3(p, 20.0, -35.0, 50.0);
        assert!(len(sub(a, b)) < 1e-9);
    }

    #[test]
    fn plane_hit_and_uv() {
        let cam = Cam::default_for(1920.0, 1080.0);
        let pl = Plane { c: [(0.0, 0.0, 0.0), (1920.0, 0.0, 0.0), (1920.0, 1080.0, 0.0), (0.0, 1080.0, 0.0)] };
        let p = pl.hit(&cam, 480.0, 270.0).unwrap();
        assert!((p.0 - 480.0).abs() < 1e-6 && (p.1 - 270.0).abs() < 1e-6 && p.2.abs() < 1e-6);
        let (u, v) = pl.uv(p);
        assert!((u - 0.25).abs() < 1e-9 && (v - 0.25).abs() < 1e-9);
    }

    #[test]
    fn spot_cone_and_falloff() {
        let l = Light {
            kind: LightKind::Spot,
            pos: (0.0, 0.0, -100.0),
            dir: (0.0, 0.0, 1.0),
            color: [1.0; 3],
            intensity: 1.0,
            cone: 30f64.to_radians(),
            feather: 0.5,
            falloff: 0,
            radius: 500.0,
            falloff_dist: 500.0,
            shadows: false,
            darkness: 1.0,
            diffusion: 0.0,
        };
        let (_, _, on_axis) = l.toward((0.0, 0.0, 0.0)).unwrap();
        let (_, _, outside) = l.toward((1000.0, 0.0, 0.0)).unwrap();
        assert!((on_axis - 1.0).abs() < 1e-9 && outside < 1e-9);
    }
}
