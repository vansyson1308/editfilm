//! What a piece of music is built of, for whoever cuts to it: pulse, bars, sections, energy, and
//! the places where it could be entered or left.
//!
//! ```text
//! mono, box-decimated to 11–22 kHz ─► level every 50 ms
//!   ├─► onset envelope and beat tracking ([`crate::remix`]) ─► is there a pulse at all?
//!   │     agreement  share of 8 s windows whose own autocorrelation peaks at the beat period
//!   │     strength   autocorrelation of the whole envelope at one, two and four beats
//!   │     evenness   spread of the beat intervals around the period
//!   ├─► accents (onset, level, change of harmony) folded over 3 or 4 beats ─► bars
//!   └─► every half second: 12 pitch classes and 8 band levels ─► novelty: how much the 8 s after
//!         differ from the 8 s before, less how much each side differs from itself ─► sections
//! ```
//!
//! Everything measured carries its own confidence, and what is not there is not made up: speech,
//! noise and free time give no beats. A label says only that sections sound alike (`A`, `B`, `A`),
//! never what they are. The same samples always give the same answer.

use crate::fft::Fft;
use crate::remix;

/// Music analysed at most; the rest is left out, and [`Structure::truncated`] says so.
pub const MAX_SECONDS: f64 = 600.0;
/// Below this confidence there is no steady pulse, and no beats are given.
pub const MIN_PULSE: f32 = 0.35;
/// Below this confidence no bars are given.
pub const MIN_METER: f32 = 0.25;
/// Seconds between two values of [`Structure::energy`].
pub const ENERGY_STEP: f64 = 0.5;

const LEVEL_STEP: f64 = 0.05;
/// Level steps in one block (half a second), the unit of sections and energy.
const PER_BLOCK: usize = 10;
const SILENT_DB: f32 = -60.0;
/// Decibels under the loudest passage at which energy reads 0.
const ENERGY_RANGE_DB: f32 = 30.0;
const FFT: usize = 2048;
const BANDS: usize = 8;
/// Blocks compared on each side of a possible section boundary (8 s).
const KERNEL: usize = 16;
/// Blocks a section has at least (6 s).
const MIN_SECTION: usize = 12;
/// Novelty (distance between the sides less the distance within them) that starts a section.
const NOVEL: f32 = 0.1;
/// Sections whose averages are closer than this share a label.
const ALIKE: f32 = 0.12;
const MAX_SECTIONS: usize = 24;
const MAX_PLACES: usize = 8;

/// Bars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meter {
    pub beats_per_bar: usize,
    pub confidence: f32,
    /// Seconds of each bar's first beat.
    pub downbeats: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub from: f64,
    pub to: f64,
    /// 0 (30 dB under the loudest passage, or more) to 1 (as loud as it gets).
    pub energy: f32,
    /// Sections with the same number sound alike.
    pub label: usize,
}

/// A place in the music, and what is measured there.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub at: f64,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Structure {
    /// Seconds analysed.
    pub seconds: f64,
    /// There was more than [`MAX_SECONDS`].
    pub truncated: bool,
    /// Nothing rises above −60 dBFS.
    pub silent: bool,
    /// Beats per minute of the best pulse found, whatever its confidence.
    pub bpm: Option<f64>,
    /// 0 to 1: how sure it is that there is a steady pulse.
    pub pulse: f32,
    /// Seconds of each beat; empty when the pulse is not steady.
    pub beats: Vec<f64>,
    pub meter: Option<Meter>,
    /// Starts of groups of four bars (an assumption about form, not a measurement).
    pub phrases: Vec<f64>,
    pub sections: Vec<Section>,
    /// Energy (as [`Section::energy`]) every [`ENERGY_STEP`] seconds.
    pub energy: Vec<f32>,
    pub entries: Vec<Place>,
    pub endings: Vec<Place>,
    /// (from, to, energy) of the quietest and the loudest passage.
    pub quietest: Option<(f64, f64, f32)>,
    pub loudest: Option<(f64, f64, f32)>,
}

/// Takes the sound in pieces of any size, keeping it at a low rate.
pub struct Collector {
    sample_rate: u32,
    factor: usize,
    sum: f32,
    count: usize,
    mono: Vec<f32>,
    truncated: bool,
}

impl Collector {
    /// `None` for a rate no recording has (under 4 kHz or over 384 kHz).
    pub fn new(sample_rate: u32) -> Option<Collector> {
        (4_000..=384_000).contains(&sample_rate).then(|| Collector {
            sample_rate,
            factor: (sample_rate as usize / 11_000).max(1),
            sum: 0.0,
            count: 0,
            mono: Vec::new(),
            truncated: false,
        })
    }

    fn rate(&self) -> f64 {
        f64::from(self.sample_rate) / self.factor as f64
    }

    /// The next stretch of planar sound; what is not a number counts as silence.
    pub fn push(&mut self, channels: &[&[f32]]) {
        let n = channels.iter().map(|c| c.len()).max().unwrap_or(0);
        let k = 1.0 / channels.len().max(1) as f32;
        let most = (MAX_SECONDS * self.rate()) as usize;
        for i in 0..n {
            if self.mono.len() >= most {
                self.truncated = true;
                return;
            }
            let x = channels.iter().filter_map(|c| c.get(i)).filter(|x| x.is_finite()).map(|x| x.clamp(-8.0, 8.0)).sum::<f32>() * k;
            self.sum += x;
            self.count += 1;
            if self.count == self.factor {
                self.mono.push(self.sum / self.factor as f32);
                (self.sum, self.count) = (0.0, 0);
            }
        }
    }

    /// Whether no more sound is needed.
    pub fn full(&self) -> bool {
        self.truncated
    }

    pub fn finish(self) -> Structure {
        let rate = self.rate();
        let mut s = Structure { seconds: self.mono.len() as f64 / rate, truncated: self.truncated, ..Default::default() };
        let levels = levels(&self.mono, rate);
        let loudest = levels.iter().copied().fold(f32::MIN, f32::max);
        if levels.is_empty() || loudest < SILENT_DB {
            s.silent = true;
            return s;
        }
        let sounding = sounding(&levels, loudest);
        let accents = pulse(&self.mono, rate, &mut s);
        if let Some(a) = accents {
            s.meter = meter(&a, &s.beats, s.pulse);
        }
        let blocks = blocks(&self.mono, rate, &levels);
        let smooth: Vec<f32> = (0..blocks.len()).map(|i| mean_db(blocks.get(i.saturating_sub(1)..(i + 3).min(blocks.len())).unwrap_or_default())).collect();
        let top = smooth.iter().copied().fold(f32::MIN, f32::max);
        let energy = |db: f32| (1.0 + (db - top) / ENERGY_RANGE_DB).clamp(0.0, 1.0);
        s.energy = blocks.iter().map(|b| energy(b.db)).collect();
        sections(&mut s, &blocks, sounding, energy);
        phrases(&mut s);
        extremes(&mut s, &smooth, sounding, energy);
        places(&mut s, &levels, loudest, sounding);
        s
    }
}

/// Analyse planar sound held in memory; `None` for an unusable sample rate.
pub fn analyze(channels: &[&[f32]], sample_rate: u32) -> Option<Structure> {
    let mut c = Collector::new(sample_rate)?;
    c.push(channels);
    Some(c.finish())
}

fn db(power: f64) -> f32 {
    (10.0 * (power + 1e-12).log10()) as f32
}

/// Level every [`LEVEL_STEP`], dBFS.
fn levels(x: &[f32], rate: f64) -> Vec<f32> {
    let step = ((rate * LEVEL_STEP).round() as usize).max(1);
    x.chunks(step).filter(|c| c.len() * 2 >= step).map(|c| db(c.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / c.len() as f64)).collect()
}

/// Seconds between which there is anything to hear.
fn sounding(levels: &[f32], loudest: f32) -> (f64, f64) {
    let gate = (loudest - 45.0).max(SILENT_DB);
    let a = levels.iter().position(|l| *l > gate).unwrap_or(0);
    let b = levels.iter().rposition(|l| *l > gate).map_or(levels.len(), |i| i + 1);
    (a as f64 * LEVEL_STEP, b as f64 * LEVEL_STEP)
}

fn mean(x: &[f32]) -> f32 {
    x.iter().sum::<f32>() / x.len().max(1) as f32
}

/// `x` less its mean, over its deviation; all 0 when it hardly varies.
fn standard(x: &[f32]) -> Vec<f32> {
    let m = mean(x);
    let sd = (x.iter().map(|v| (v - m).powi(2)).sum::<f32>() / x.len().max(1) as f32).sqrt();
    x.iter().map(|v| if sd > 1e-3 { ((v - m) / sd).clamp(-3.0, 3.0) } else { 0.0 }).collect()
}

// ------------------------------------------------------------------------------------------ pulse

/// Autocorrelation of `e` around `lag` (the best within 4 %), over its power; `e` has mean 0.
fn periodic(e: &[f32], lag: f64) -> f32 {
    let power = e.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / e.len().max(1) as f64;
    let (lo, hi) = ((lag * 0.96).floor().max(1.0) as usize, (lag * 1.04).ceil() as usize);
    let mut best = 0.0f64;
    for l in lo..=hi {
        let Some(late) = e.get(l..).filter(|x| x.len() * 4 >= e.len()) else { break };
        best = best.max(e.iter().zip(late).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum::<f64>() / late.len() as f64);
    }
    if power > 1e-9 { (best / power).clamp(0.0, 1.0) as f32 } else { 0.0 }
}

/// How much the sound rises at the beats, dB (the median), its highs counting more. The onset
/// envelope is relative, so the ripple of a held tone would otherwise pass for a beat.
fn rise(x: &[f32], rate: f64, beats: impl Iterator<Item = i64>) -> f32 {
    let step = ((rate * 0.02) as usize).max(1);
    let level = |from: usize| {
        let part = x.get(from..from + step + 1).unwrap_or_default();
        db(part.windows(2).map(|w| f64::from(w[1] - w[0]).powi(2)).sum::<f64>() / step as f64)
    };
    let mut rises: Vec<f32> = beats
        .map(|b| {
            let at = b.max(0) as usize;
            let before = (1..=4).filter_map(|k| at.checked_sub(k * step)).map(level).fold(f32::MAX, f32::min);
            let after = (0..4).map(|k| level(at + k * step)).fold(f32::MIN, f32::max);
            if before < f32::MAX { after - before } else { 0.0 }
        })
        .collect();
    rises.sort_by(f32::total_cmp);
    rises.get(rises.len() / 2).copied().unwrap_or(0.0)
}

/// Finds the beats, how far to trust them, and how strongly each is accented. The tracker always
/// finds some path through the onsets; only the checks here say whether it means anything.
fn pulse(x: &[f32], rate: f64, s: &mut Structure) -> Option<Vec<f32>> {
    // the tracker wants a whole rate; the difference (under a hundredth of a percent) is put back
    let whole = rate.round() as u32;
    let a = remix::analyze(&[x], whole).ok()?;
    let (env, n, hop) = remix::onset_envelope(x, whole);
    let period = a.period / hop as f64;
    if !period.is_finite() || period < 2.0 {
        return None;
    }
    s.bpm = Some(a.bpm);
    let centred = |e: &[f32]| {
        let m = mean(e);
        e.iter().map(|v| v - m).collect::<Vec<f32>>()
    };
    // each stretch of 8 s on its own: a pulse is there most of the time, a chance match is not
    let window = ((8.0 * rate / hop as f64) as usize).max((period * 6.0) as usize);
    let parts: Vec<&[f32]> = if env.len() <= window { vec![&env] } else { env.windows(window).step_by((window / 2).max(1)).collect() };
    let agree = parts
        .iter()
        .map(|w| {
            let c = centred(w);
            // a beat may be told by every beat or by every second one
            let r = periodic(&c, period).max(periodic(&c, period * 2.0));
            ((r - 0.15) / 0.2).clamp(0.0, 1.0)
        })
        .sum::<f32>()
        / parts.len().max(1) as f32;
    let e = centred(&env);
    let strength = (periodic(&e, period).max(periodic(&e, period * 2.0)) + periodic(&e, period * 4.0)) / 2.0;
    let gaps: Vec<f64> = a.beats.windows(2).map(|w| (w[1] - w[0]) as f64 / a.period).collect();
    let spread = (gaps.iter().map(|g| (g - 1.0).powi(2)).sum::<f64>() / gaps.len().max(1) as f64).sqrt();
    let even = (1.0 - (spread - 0.02) / 0.13).clamp(0.0, 1.0) as f32;
    let lead = remix::beat_lead(whole);
    let struck = ((rise(x, rate, a.beats.iter().map(|b| b + lead)) - 0.3) / 0.7).clamp(0.0, 1.0);
    s.pulse = (agree * even * struck * ((strength - 0.1) / 0.25).clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if s.pulse < MIN_PULSE {
        return None;
    }
    s.beats = a.beats.iter().map(|b| (b + lead) as f64 / rate).collect();
    let max_in = |at: usize| env.get(at.saturating_sub(2)..(at + 3).min(env.len())).unwrap_or_default().iter().copied().fold(0.0f32, f32::max);
    let onset: Vec<f32> = a.beats.iter().map(|b| max_in(((b + lead).max(0) as usize + 3 * hop / 4).saturating_sub(n) / hop)).collect();
    let near = (rate * 0.1) as usize;
    let level: Vec<f32> = a
        .beats
        .iter()
        .map(|b| {
            let at = (b + lead).max(0) as usize;
            let part = x.get(at.min(x.len())..(at + near).min(x.len())).unwrap_or_default();
            db(part.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / part.len().max(1) as f64)
        })
        .collect();
    let m = a.beats.len();
    let turn: Vec<f32> = (0..m).map(|i| i.checked_sub(1).and_then(|p| a.sim.get(p * m + i)).map_or(0.0, |v| 1.0 - v)).collect();
    let (o, l, t) = (standard(&onset), standard(&level), standard(&turn));
    Some(o.iter().zip(&l).zip(&t).map(|((o, l), t)| o + l + t).collect())
}

/// Bars: which of every four (or three) beats is accented most, and by how much more than the
/// runner-up. Four is taken unless three fits clearly better.
fn meter(accent: &[f32], beats: &[f64], pulse: f32) -> Option<Meter> {
    let fit = |per: usize| -> Option<(f32, usize)> {
        if accent.len() < per * 4 {
            return None;
        }
        let mut score: Vec<(f32, usize)> = (0..per).map(|p| (mean(&accent.iter().skip(p).step_by(per).copied().collect::<Vec<f32>>()), p)).collect();
        score.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let bars = (accent.len() / per) as f32;
        // what chance alone puts between two phases shrinks with the number of bars
        let margin = score.first()?.0 - score.get(1)?.0 - 1.5 / bars.sqrt();
        Some(((margin / 1.5).clamp(0.0, 1.0), score.first()?.1))
    };
    let four = fit(4);
    let three = fit(3).filter(|t| t.0 > four.map_or(0.0, |f| f.0) + 0.2);
    let (per, (c, phase)) = three.map(|t| (3, t)).or(four.map(|f| (4, f)))?;
    let confidence = c * pulse;
    (confidence >= MIN_METER).then(|| Meter { beats_per_bar: per, confidence, downbeats: beats.iter().skip(phase).step_by(per).copied().collect() })
}

// --------------------------------------------------------------------------------------- sections

/// Half a second of music.
#[derive(Clone, Copy, Default)]
struct Block {
    db: f32,
    /// Pitch classes, unit length (all 0 without any).
    chroma: [f32; 12],
    /// Level of each band, dB over −80.
    bands: [f32; BANDS],
}

fn mean_db(b: &[Block]) -> f32 {
    db(b.iter().map(|b| 10f64.powf(f64::from(b.db) / 10.0)).sum::<f64>() / b.len().max(1) as f64)
}

fn blocks(x: &[f32], rate: f64, levels: &[f32]) -> Vec<Block> {
    let fft = Fft::new(FFT);
    let window: Vec<f32> = (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let hz = |k: usize| k as f64 * rate / FFT as f64;
    let pitch: Vec<Option<usize>> =
        (0..=FFT / 2).map(|k| (80.0..=2000.0).contains(&hz(k)).then(|| (12.0 * (hz(k) / 440.0).log2()).round().rem_euclid(12.0) as usize % 12)).collect();
    // bands an equal ratio apart from 60 Hz to 5 kHz
    let band: Vec<Option<usize>> =
        (0..=FFT / 2).map(|k| (60.0..5000.0).contains(&hz(k)).then(|| (((hz(k) / 60.0).ln() / (5000.0f64 / 60.0).ln()) * BANDS as f64) as usize)).collect();
    let (mut re, mut im) = (vec![0f32; FFT], vec![0f32; FFT]);
    let len = (rate * LEVEL_STEP).round().max(1.0) as usize * PER_BLOCK;
    let scale = 4.0 / (FFT as f64).powi(2);
    levels
        .chunks(PER_BLOCK)
        .enumerate()
        .map(|(b, l)| {
            let (mut chroma, mut bands) = ([0f64; 12], [0f64; BANDS]);
            let mut frames = 0u32;
            let start = b * len;
            for at in (start..start + len).step_by(FFT / 2) {
                for (i, w) in window.iter().enumerate() {
                    re[i] = x.get(at + i).copied().unwrap_or(0.0) * w;
                    im[i] = 0.0;
                }
                fft.forward(&mut re, &mut im);
                frames += 1;
                for (k, (r, i)) in re.iter().zip(&im).take(FFT / 2 + 1).enumerate() {
                    let p = (f64::from(*r).powi(2) + f64::from(*i).powi(2)) * scale;
                    if let Some(c) = pitch.get(k).copied().flatten().and_then(|c| chroma.get_mut(c)) {
                        *c += p;
                    }
                    if let Some(c) = band.get(k).copied().flatten().and_then(|c| bands.get_mut(c)) {
                        *c += p;
                    }
                }
            }
            let mean = l.iter().map(|d| 10f64.powf(f64::from(*d) / 10.0)).sum::<f64>() / l.len().max(1) as f64;
            let root = chroma.map(f64::sqrt);
            let norm = root.iter().map(|v| v * v).sum::<f64>().sqrt();
            Block {
                db: db(mean),
                chroma: root.map(|v| if norm > 1e-5 { (v / norm) as f32 } else { 0.0 }),
                bands: bands.map(|v| (db(v / f64::from(frames.max(1))) + 80.0).max(0.0)),
            }
        })
        .collect()
}

/// How differently two blocks sound, 0 (alike) to about 1: harmony, and level by band.
fn distance(a: &Block, b: &Block) -> f32 {
    let dot: f32 = a.chroma.iter().zip(&b.chroma).map(|(x, y)| x * y).sum();
    let tone = a.bands.iter().zip(&b.bands).map(|(x, y)| (x - y).abs()).sum::<f32>() / BANDS as f32;
    0.5 * (1.0 - dot.clamp(0.0, 1.0)) + 0.5 * (tone / 20.0).min(1.0)
}

fn average(b: &[Block]) -> Block {
    let mut out = Block { db: mean_db(b), ..Default::default() };
    let k = 1.0 / b.len().max(1) as f32;
    for x in b {
        out.chroma.iter_mut().zip(&x.chroma).for_each(|(o, v)| *o += v * k);
        out.bands.iter_mut().zip(&x.bands).for_each(|(o, v)| *o += v * k);
    }
    let norm = out.chroma.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-5 {
        out.chroma.iter_mut().for_each(|v| *v /= norm);
    }
    out
}

/// How much what follows block `i` differs from what came before it, beyond how much each differs
/// from itself (so a repeating chord sequence is not a change).
fn novelty(b: &[Block], i: usize) -> f32 {
    let k = KERNEL.min(i).min(b.len().saturating_sub(i));
    if k < 4 {
        return 0.0;
    }
    let (Some(before), Some(after)) = (b.get(i - k..i), b.get(i..i + k)) else { return 0.0 };
    let across = |x: &[Block], y: &[Block]| x.iter().flat_map(|p| y.iter().map(move |q| distance(p, q))).sum::<f32>() / (x.len() * y.len()).max(1) as f32;
    across(before, after) - 0.5 * (across(before, before) + across(after, after))
}

/// The beat, or first beat of a bar, a boundary found on the half-second grid belongs to.
fn snap(s: &Structure, t: f64) -> f64 {
    let nearest = |of: &[f64], within: f64| {
        let i = of.partition_point(|b| *b < t);
        let near = |j: usize| of.get(j).copied().filter(|b| (b - t).abs() <= within);
        match (i.checked_sub(1).and_then(near), near(i)) {
            (Some(a), Some(b)) => Some(if t - a <= b - t { a } else { b }),
            (a, b) => a.or(b),
        }
    };
    s.meter.as_ref().and_then(|m| nearest(&m.downbeats, 1.1)).or_else(|| nearest(&s.beats, 0.6)).unwrap_or(t)
}

fn sections(s: &mut Structure, blocks: &[Block], sounding: (f64, f64), energy: impl Fn(f32) -> f32) {
    let (first, last) = ((sounding.0 / ENERGY_STEP) as usize, ((sounding.1 / ENERGY_STEP).ceil() as usize).min(blocks.len()));
    let Some(heard) = blocks.get(first..last).filter(|b| !b.is_empty()) else { return };
    let new: Vec<f32> = (0..heard.len()).map(|i| novelty(heard, i)).collect();
    let mut peaks: Vec<usize> = (1..heard.len())
        .filter(|&i| {
            let v = new.get(i).copied().unwrap_or(0.0);
            let around = new.get(i.saturating_sub(MIN_SECTION / 2)..(i + MIN_SECTION / 2 + 1).min(new.len())).unwrap_or_default();
            v >= NOVEL && around.iter().all(|o| *o <= v)
        })
        .collect();
    // the clearest first, each far enough from those already taken and from the ends
    peaks.sort_by(|a, b| new[*b].total_cmp(&new[*a]).then(a.cmp(b)));
    let mut cuts: Vec<usize> = vec![0, heard.len()];
    for p in peaks {
        if cuts.len() <= MAX_SECTIONS && cuts.iter().all(|c| c.abs_diff(p) >= if *c == 0 || *c == heard.len() { 6 } else { MIN_SECTION }) {
            cuts.push(p);
        }
    }
    cuts.sort_unstable();
    let mut known: Vec<Block> = Vec::new();
    let mut at = sounding.0;
    for w in cuts.windows(2) {
        let part = heard.get(w[0]..w[1]).unwrap_or_default();
        let avg = average(part);
        let near = known.iter().enumerate().map(|(i, k)| (distance(k, &avg), i)).min_by(|a, b| a.0.total_cmp(&b.0));
        let label = near.filter(|n| n.0 < ALIKE).map_or(known.len(), |n| n.1);
        if label == known.len() {
            known.push(avg);
        }
        let to = if w[1] == heard.len() { sounding.1.min(s.seconds) } else { snap(s, (first + w[1]) as f64 * ENERGY_STEP).max(at) };
        s.sections.push(Section { from: at, to, energy: energy(avg.db), label });
        at = to;
    }
}

/// Groups of four bars, counted from the section that starts nearest to a bar.
fn phrases(s: &mut Structure) {
    let Some(m) = &s.meter else { return };
    let bars = &m.downbeats;
    let mut votes = [0usize; 4];
    for x in &s.sections {
        if let Some(i) = bars.iter().position(|b| (b - x.from).abs() < 0.3) {
            votes[i % 4] += 1;
        }
    }
    let phase = (0..4).max_by_key(|p| (votes[*p], 4 - p)).unwrap_or(0);
    s.phrases = bars.iter().skip(phase).step_by(4).copied().collect();
}

fn extremes(s: &mut Structure, smooth: &[f32], sounding: (f64, f64), energy: impl Fn(f32) -> f32) {
    let (first, last) = ((sounding.0 / ENERGY_STEP).ceil() as usize, ((sounding.1 / ENERGY_STEP) as usize).min(smooth.len()));
    // a passage is two seconds: the block, the one before it and the two after
    let at = |i: usize| {
        let from = i.saturating_sub(1) as f64 * ENERGY_STEP;
        (from.max(sounding.0), (from + 2.0).min(sounding.1), energy(smooth.get(i).copied().unwrap_or(-120.0)))
    };
    let inside = || (first..last.max(first + 1).min(smooth.len())).filter(|i| smooth.get(*i).is_some());
    s.loudest = inside().max_by(|a, b| smooth[*a].total_cmp(&smooth[*b]).then(b.cmp(a))).map(at);
    s.quietest = inside().min_by(|a, b| smooth[*a].total_cmp(&smooth[*b]).then(a.cmp(b))).map(at);
}

// ----------------------------------------------------------------------------- where to come and go

/// Runs of at least 0.3 s, inside the music, at least 18 dB under what surrounds them.
fn rests(levels: &[f32], loudest: f32) -> Vec<(usize, usize)> {
    let mut sorted: Vec<f32> = levels.iter().copied().filter(|l| *l > loudest - 45.0).collect();
    sorted.sort_by(f32::total_cmp);
    let gate = sorted.get(sorted.len() / 2).copied().unwrap_or(loudest) - 18.0;
    let mut out = Vec::new();
    let mut start = None;
    for (i, l) in levels.iter().enumerate() {
        match (start, *l < gate) {
            (None, true) => start = Some(i),
            (Some(a), false) => {
                if a > 0 && i - a >= 6 {
                    out.push((a, i));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// `A` to `Z`, then `A2`…
pub fn label_name(label: usize) -> String {
    let c = char::from(b'A' + (label % 26) as u8);
    if label < 26 { c.to_string() } else { format!("{c}{}", label / 26 + 1) }
}

fn places(s: &mut Structure, levels: &[f32], loudest: f32, sounding: (f64, f64)) {
    let sec = |i: usize| i as f64 * LEVEL_STEP;
    let rests = rests(levels, loudest);
    let mut entries = vec![Place { at: sounding.0, why: "the sound begins".into() }];
    let mut endings: Vec<Place> = Vec::new();
    for w in s.sections.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (from, to) = (label_name(a.label), label_name(b.label));
        let step = b.energy - a.energy;
        let how = if step.abs() < 0.08 { "at about the same energy".into() } else { format!("energy {:.2} to {:.2}", a.energy, b.energy) };
        entries.push(Place { at: b.from, why: format!("section {to} starts after {from}, {how}") });
        if step < -0.15 {
            endings.push(Place { at: b.from, why: format!("section {from} ends and it gets quieter, {how}") });
        }
    }
    let mut longest: Vec<&(usize, usize)> = rests.iter().collect();
    longest.sort_by(|a, b| (b.1 - b.0).cmp(&(a.1 - a.0)).then(a.0.cmp(&b.0)));
    for (a, b) in longest.into_iter().take(4) {
        let long = sec(b - a);
        endings.push(Place { at: sec(*a), why: format!("the sound drops away for {long:.1} s") });
        entries.push(Place { at: sec(*b), why: format!("the sound comes back after {long:.1} s of quiet") });
    }
    // the end itself: a decay to nothing, or a stop at full level
    let end = (sounding.1 / LEVEL_STEP) as usize;
    let level = |a: usize, b: usize| mean(levels.get(a.min(levels.len())..b.min(levels.len())).unwrap_or_default());
    let (before, last) = (level(end.saturating_sub(80), end.saturating_sub(40)), level(end.saturating_sub(6), end));
    if levels.len() >= 40 && before - last >= 12.0 {
        // where the fall begins: the last time it was near the level before it
        let from = levels.get(..end.min(levels.len())).unwrap_or_default().iter().rposition(|l| *l >= before - 3.0).map_or(sounding.1, |i| sec(i + 1));
        endings.push(Place { at: sounding.1, why: format!("it dies away by itself from {from:.1} s and is over here") });
    } else if !s.truncated {
        endings.push(Place { at: sounding.1, why: "it stops here at full level, without a decay: the last sound, but fade it if it reads as cut off".into() });
    }
    s.entries = tidy(entries);
    s.endings = tidy(endings);
}

/// In order of time, one for each place (within 0.4 s), the first [`MAX_PLACES`] as they were
/// listed: the most useful are listed first.
fn tidy(all: Vec<Place>) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    // what is listed last (the end) must survive the cap too
    let (head, tail) = all.split_at(all.len().saturating_sub(1));
    for p in tail.iter().chain(head) {
        if out.len() < MAX_PLACES && out.iter().all(|o| (o.at - p.at).abs() > 0.4) {
            out.push(p.clone());
        }
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remix::test_music;
    use crate::speech::test_signals::{noise, speech, tone};

    const SR: u32 = 48_000;

    fn run(x: &[f32]) -> Structure {
        analyze(&[x], SR).unwrap()
    }

    /// Clicks at `bpm`, every `per`-th louder; `jitter` seconds of wander.
    fn clicks(secs: f64, bpm: f64, per: usize, jitter: f64) -> Vec<f32> {
        let mut x = vec![0f32; (secs * f64::from(SR)) as usize];
        let mut t = 0.0;
        for k in 0.. {
            let at = ((t + 0.25) * f64::from(SR)) as usize;
            if at >= x.len() {
                break;
            }
            let amp = if k % per == 0 { 0.9 } else { 0.25 };
            for i in 0..2400.min(x.len() - at) {
                let s = i as f64 / f64::from(SR);
                x[at + i] += (amp * (-s * 60.0).exp() * (std::f64::consts::TAU * 1000.0 * s).sin()) as f32;
            }
            // a wander that never repeats
            t += 60.0 / bpm + jitter * (k as f64 * 2.399).sin();
        }
        x
    }

    #[test]
    fn accented_clicks_give_tempo_beats_and_bars() {
        for (bpm, per) in [(120.0, 4), (96.0, 4), (132.0, 3)] {
            let s = run(&clicks(30.0, bpm, per, 0.0));
            assert!((s.bpm.unwrap() - bpm).abs() < 1.0, "{:?}", s.bpm);
            assert!(s.pulse > 0.8, "{}", s.pulse);
            let m = s.meter.as_ref().unwrap_or_else(|| panic!("no bars at {bpm}/{per}"));
            assert_eq!(m.beats_per_bar, per);
            let bar = 60.0 / bpm * per as f64;
            for d in &m.downbeats {
                let k = (d - 0.25) / bar;
                assert!((k - k.round()).abs() * bar < 0.04, "downbeat at {d}");
            }
        }
    }

    #[test]
    fn even_clicks_have_beats_but_no_made_up_bars() {
        let s = run(&clicks(20.0, 110.0, 1, 0.0));
        assert!(s.pulse > 0.8 && s.beats.len() > 25);
        assert!(s.meter.is_none(), "{:?}", s.meter);
        assert!(s.phrases.is_empty());
    }

    #[test]
    fn a_pulse_that_wanders_a_little_is_trusted_less() {
        let at = |jitter| run(&clicks(40.0, 100.0, 4, jitter)).pulse;
        let (exact, loose, free) = (at(0.0), at(0.03), at(0.1));
        assert!(exact > 0.95 && loose < exact - 0.05 && loose > free && free < 0.1, "{exact} {loose} {free}");
        // plucked notes, two a second: no drums needed
        let s = run(&crate::speech::test_signals::plucked(30.0, SR, 2.0, 3.0, 0.3));
        assert!((s.bpm.unwrap() - 120.0).abs() < 1.0 && s.pulse > 0.8, "{:?} {}", s.bpm, s.pulse);
    }

    #[test]
    fn music_is_steady_and_its_bars_are_found() {
        let (m, truth) = test_music(SR, 120.0, 24, 3);
        let refs: Vec<&[f32]> = m.iter().map(Vec::as_slice).collect();
        let s = analyze(&refs, SR).unwrap();
        assert!((s.bpm.unwrap() - 120.0).abs() < 1.0 && s.pulse > 0.6, "{:?} {}", s.bpm, s.pulse);
        let on = s.beats.iter().filter(|b| truth.iter().any(|t| (*t as f64 / f64::from(SR) - **b).abs() < 0.05)).count();
        assert!(on * 10 >= s.beats.len() * 9, "{on} of {}", s.beats.len());
        let m = s.meter.unwrap();
        assert_eq!(m.beats_per_bar, 4);
        assert!(m.downbeats.iter().all(|d| (d / 2.0 - (d / 2.0).round()).abs() < 0.05), "{:?}", m.downbeats);
    }

    #[test]
    fn speech_noise_tones_and_free_time_have_no_pulse() {
        let free = clicks(40.0, 100.0, 1, 0.22);
        // phrases of uneven length with pauses, as people talk
        let talk = speech(40.0, SR, 0.4, |t| (t * 0.37).fract() > 0.22 && (t * 0.83 + (t * 0.21).sin()).fract() > 0.18);
        for (name, x) in [("speech", talk), ("noise", noise(30.0, SR, 0.2, 9)), ("tone", tone(30.0, SR, 330.0, 0.3)), ("free", free)] {
            let s = run(&x);
            assert!(s.pulse < MIN_PULSE && s.beats.is_empty() && s.meter.is_none(), "{name}: {} at {:?}", s.pulse, s.bpm);
            assert!(!s.sections.is_empty() && !s.silent, "{name}");
        }
    }

    /// Three passages, the last like the first.
    fn aba() -> Vec<f32> {
        let chord = |t: f64, f: [f64; 3], amp: f64| f.iter().map(|f| (std::f64::consts::TAU * f * t).sin()).sum::<f64>() * amp;
        (0..60 * SR as usize)
            .map(|i| {
                let t = i as f64 / f64::from(SR);
                if (20.0..40.0).contains(&t) { chord(t, [311.1, 466.2, 1244.5], 0.2) as f32 } else { chord(t, [220.0, 261.6, 329.6], 0.05) as f32 }
            })
            .collect()
    }

    #[test]
    fn a_middle_part_is_found_and_the_return_is_recognised() {
        let s = run(&aba());
        let labels: Vec<usize> = s.sections.iter().map(|x| x.label).collect();
        assert_eq!(labels, [0, 1, 0], "{:?}", s.sections);
        assert!((s.sections[1].from - 20.0).abs() <= 0.5 && (s.sections[1].to - 40.0).abs() <= 0.5, "{:?}", s.sections);
        assert!(s.sections[1].energy > s.sections[0].energy + 0.2);
        let (from, to, _) = s.loudest.unwrap();
        assert!(from >= 19.0 && to <= 41.0);
        assert!(s.entries.iter().any(|e| (e.at - 20.0).abs() <= 0.5), "{:?}", s.entries);
        assert!(s.endings.iter().any(|e| (e.at - 40.0).abs() <= 0.5), "{:?}", s.endings);
        assert_eq!(s.energy.len(), 120);
    }

    #[test]
    fn a_rest_and_a_final_decay_are_places_to_leave() {
        let mut x = clicks(30.0, 120.0, 4, 0.0);
        x.iter_mut().zip(tone(30.0, SR, 220.0, 0.2)).for_each(|(a, b)| *a += b);
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f64 / f64::from(SR);
            if (14.0..15.2).contains(&t) {
                *v = 0.0;
            }
            if t > 26.0 {
                *v *= (-(t - 26.0) * 1.6).exp() as f32;
            }
        }
        let s = run(&x);
        assert!(s.endings.iter().any(|e| (e.at - 14.0).abs() < 0.15), "{:?}", s.endings);
        assert!(s.entries.iter().any(|e| (e.at - 15.2).abs() < 0.15), "{:?}", s.entries);
        assert!(s.endings.last().unwrap().why.contains("dies away"), "{:?}", s.endings);
    }

    #[test]
    fn silence_and_scraps_are_told_apart_from_music() {
        assert!(run(&vec![0.0; SR as usize * 5]).silent);
        assert!(run(&[]).silent);
        for n in [1, 7, 100, 2000, 20_000] {
            let s = run(&tone(1.0, SR, 440.0, 0.5)[..n]);
            assert!(s.beats.is_empty() && s.meter.is_none(), "{n}");
        }
        assert!(analyze(&[&[0.5; 100]], 0).is_none() && analyze(&[&[0.5; 100]], u32::MAX).is_none());
        assert!(analyze(&[], SR).unwrap().silent);
    }

    #[test]
    fn samples_that_are_not_numbers_count_as_silence() {
        let mut x = clicks(20.0, 120.0, 4, 0.0);
        for (i, v) in x.iter_mut().enumerate().step_by(997) {
            *v = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX][i % 4];
        }
        let s = run(&x);
        assert!(s.energy.iter().all(|e| e.is_finite()) && s.pulse.is_finite());
        assert!(run(&vec![f32::NAN; 100_000]).silent);
    }

    #[test]
    fn pieces_of_any_size_give_the_same_answer_and_length_is_bounded() {
        let x = clicks(20.0, 120.0, 4, 0.0);
        let mut c = Collector::new(SR).unwrap();
        let mut at = 0;
        for n in [1, 3, 4801, 77].iter().cycle() {
            if at >= x.len() {
                break;
            }
            c.push(&[&x[at..(at + n).min(x.len())]]);
            at += n;
        }
        assert_eq!(c.finish(), run(&x));
        let mut c = Collector::new(8_000).unwrap();
        let part = vec![0.1f32; 80_000];
        for _ in 0..70 {
            c.push(&[&part]);
        }
        assert!(c.full());
        let s = c.finish();
        assert!(s.truncated && (s.seconds - MAX_SECONDS).abs() < 0.1);
    }

    #[test]
    fn labels_go_on_after_z() {
        assert_eq!([label_name(0), label_name(25), label_name(26), label_name(53)], ["A", "Z", "A2", "B3"]);
    }
}
