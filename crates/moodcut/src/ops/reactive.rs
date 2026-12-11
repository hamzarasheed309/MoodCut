//! Audio-reactive motion graphics: the sound of a clip measured once (32-band
//! spectrum, stereo levels, waveform) and kept in the project, for the Audio
//! Spectrum and Audio Waveform effects and for `audiokeys` (After Effects'
//! Convert Audio to Keyframes: a null whose sliders follow the sound, to link
//! anything to).

use super::exec::{Exec, A};
use crate::model::anim::{Anim, Ease, Key};
use crate::model::project::*;
use crate::model::time::fmt_t;
use crate::model::value::Val;
use anyhow::{anyhow, bail, Result};
use std::collections::BTreeMap;

/// Effects that read a layer's sound.
pub const AUDIO_FX: &[&str] = &["audiospectrum", "audiowaveform"];

impl<'a> Exec<'a> {
    /// The media (with sound) behind a layer id/name, or a media id itself.
    pub(crate) fn audio_media_of(&self, key: &str) -> Option<String> {
        if let Some(it) = self.p.item(key) {
            let m = self.p.media(it.src.as_deref()?)?;
            return (m.has_audio || m.kind == MediaKind::Audio).then(|| m.id.clone());
        }
        let m = self.p.media(key)?;
        (m.has_audio || m.kind == MediaKind::Audio).then(|| m.id.clone())
    }

    /// Measures a media file's sound for audio-reactive effects (once).
    pub(crate) fn ensure_audio(&mut self, media: &str) -> Result<()> {
        if self.p.audio.contains_key(media) {
            return Ok(());
        }
        let v = self.env.analyze(self.p, media, "audio", &BTreeMap::new())?;
        let s = |k: &str| crate::model::project::b64::decode(v[k].as_str().unwrap_or(""));
        let f = AudioFeat {
            fps: v["fps"].as_f64().unwrap_or(30.0),
            bands: v["bands"].as_u64().unwrap_or(32) as u32,
            spec: s("spec"),
            level: s("level"),
            wrate: v["wrate"].as_f64().unwrap_or(400.0),
            wave: s("wave"),
        };
        if f.frames() == 0 {
            bail!("{media}: no sound to measure");
        }
        self.note(format!("measured the sound of {media} ({} frames) for audio-reactive effects", f.frames()));
        self.p.audio.insert(media.to_string(), f);
        Ok(())
    }

    /// After `fx`: measures the sound any audio spectrum / waveform effect in the comp reads.
    pub(crate) fn audio_fx_hook(&mut self) -> Result<()> {
        let mut need = vec![];
        let mut warn = vec![];
        for it in self.comp().items() {
            for e in it.fx.iter().filter(|e| AUDIO_FX.contains(&e.kind.as_str())) {
                let layer = e.props.get("audio").map(|a| a.v.str()).unwrap_or_default();
                if layer.is_empty() {
                    continue;
                }
                match self.audio_media_of(&layer) {
                    Some(m) if !self.p.audio.contains_key(&m) => need.push(m),
                    Some(_) => {}
                    None => warn.push(format!("{}.{} {}: '{layer}' has no sound (audio= a clip or media with sound)", it.id, e.id, e.kind)),
                }
            }
        }
        for w in warn {
            self.warn(w);
        }
        need.sort();
        need.dedup();
        for m in need {
            self.ensure_audio(&m)?;
        }
        Ok(())
    }

    /// `audiokeys <clip|media> [bands=3] [smooth=2] [at=] [as=name]`: a null whose sliders
    /// follow the sound (0-100, -60..0 dB): f1 Both Channels, f2 Left, f3 Right, and with
    /// bands=3 f4 Bass (<250 Hz), f5 Mids, f6 Treble (>4 kHz).
    pub fn c_audiokeys(&mut self, a: &mut A) -> Result<()> {
        let spec = a.shift().ok_or_else(|| anyhow!("audiokeys <clip|media> [bands=3] [smooth=2] [as=name]"))?;
        let media = self.audio_media_of(&spec).ok_or_else(|| anyhow!("'{spec}' has no sound (a clip or media with audio)"))?;
        let bands = a.take(&["bands"]).map(|v| v.parse::<u32>()).transpose()?.unwrap_or(0);
        if !matches!(bands, 0 | 3) {
            bail!("bands=3 (bass, mids, treble) or 0");
        }
        let smooth = a.take(&["smooth", "smoothing"]).map(|v| v.parse::<usize>()).transpose()?.unwrap_or(2).min(30);
        let alias = a.take(&["as", "name"]).unwrap_or_else(|| "Audio Amplitude".into());
        // the time the null spans and how its time maps to the media
        let (start, dur, src_in, speed) = match self.p.item(&spec) {
            Some(it) => (it.start, it.dur, it.src_in, it.speed()),
            None => {
                let at = a.take(&["at", "start"]).map(|s| self.time(&s)).transpose()?.unwrap_or(0.0);
                let d = self.p.media(&media).map(|m| m.dur).unwrap_or(10.0);
                (at, d.max(0.1), 0.0, 1.0)
            }
        };
        self.ensure_audio(&media)?;
        let script = format!(
            "null at={} dur={} as={}\nfx $ slider\nfx $ slider\nfx $ slider{}",
            crate::model::value::fmt_num(start),
            crate::model::value::fmt_num(dur),
            super::lex::quote(&alias),
            if bands == 3 { "\nfx $ slider\nfx $ slider\nfx $ slider" } else { "" }
        );
        let cur = self.comp.clone();
        let ids = self.run_sub(&cur, &script, true)?;
        let nid = ids.first().cloned().ok_or_else(|| anyhow!("no null made"))?;
        let feat = self.p.audio.get(&media).cloned().unwrap_or_default();
        let fps = self.comp().fps.max(1.0);
        let n = (dur * fps).ceil() as usize + 1;
        let nb = feat.bands as usize;
        let range = |lo: usize, hi: usize, s: &[f32]| s[lo.min(s.len())..hi.min(s.len())].iter().copied().fold(0.0f32, f32::max);
        let mut series: Vec<Vec<f64>> = vec![vec![0.0; n]; if bands == 3 { 6 } else { 3 }];
        for i in 0..n {
            let tl = i as f64 / fps;
            let st = src_in + tl * speed;
            let (l, r) = feat.level_at(st);
            series[0][i] = ((l + r) * 0.5 * 100.0) as f64;
            series[1][i] = (l * 100.0) as f64;
            series[2][i] = (r * 100.0) as f64;
            if bands == 3 && nb >= 32 {
                let s = feat.spectrum(st, 1.0 / feat.fps.max(1.0));
                series[3][i] = (range(0, 11, &s) * 100.0) as f64;
                series[4][i] = (range(11, 25, &s) * 100.0) as f64;
                series[5][i] = (range(25, 32, &s) * 100.0) as f64;
            }
        }
        let l = self.relocate(&nid)?;
        let it = self.item_mut_at(l);
        for (k, s) in series.iter().enumerate() {
            let sm: Vec<f64> = (0..n)
                .map(|i| {
                    let (a0, a1) = (i.saturating_sub(smooth / 2), (i + smooth / 2 + 1).min(n));
                    s[a0..a1].iter().sum::<f64>() / (a1 - a0) as f64
                })
                .collect();
            let keys: Vec<Key> = sm.iter().enumerate().map(|(i, v)| Key { t: i as f64 / fps, v: Val::N((v * 100.0).round() / 100.0), e: Ease::Linear }).collect();
            if let Some(fx) = it.fx.get_mut(k) {
                let mut an = Anim::new(Val::N(0.0));
                an.set_keys(keys);
                fx.props.insert("value".into(), an);
            }
        }
        let names = if bands == 3 { "f1 both, f2 left, f3 right, f4 bass, f5 mids, f6 treble" } else { "f1 both, f2 left, f3 right" };
        self.note(format!("+{nid} '{alias}' {}-{}: sliders {names} (0-100) follow {media}; link to them: link <ids> scale to={nid}.f1 mult=0.01 add=1", fmt_t(start), fmt_t(start + dur)));
        Ok(())
    }
}
