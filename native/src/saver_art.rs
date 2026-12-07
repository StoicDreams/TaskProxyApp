//! What the screen savers draw (`screen_saver.rs`), as functions of the time since they showed, so their motion is
//! tested without drawing. Made for OLED and HDR screens: true black nearly everywhere, nothing bright, nothing that
//! flashes, and nothing that stays in one place (anything shown drifts, fades and comes back somewhere else), at a
//! few frames a second, and none at all while nothing moves.

use crate::screen_saver::Saver;
use fabric_ui::{Color, Rect, Ui, Vec2, vec2};
use std::f64::consts::TAU;

/// The brightest any saver draws, of full white (sRGB): dim on an HDR screen too.
pub const MAX_LEVEL: f32 = 0.45;

/// How fast a saver moves: as it shows over the screens, or quickened in Settings' small preview, so it can be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Full,
    Preview,
}

/// Something between 0 and 1 for `seed`, the same each time.
fn unit(seed: u64) -> f64 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// --- Rainbow Shimmer ----------------------------------------------------------------------------

/// A rainbow band gliding across, while one does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Where its middle is, as a share of the screen's width: from off the left edge to off the right (or back).
    pub center: f32,
    /// How wide it is, as a share of the screen's width.
    pub width: f32,
    /// How far its top leans from its bottom, as a share of the screen's width.
    pub slant: f32,
    /// How bright it is now, 0 to 1 (faded in and out at the ends of its glide).
    pub strength: f32,
    /// Where its rainbow starts (0 to 1 round the colours).
    pub hue: f32,
}

/// When the first band starts, how often one does, and how long each glides, in seconds.
fn shimmer_times(pace: Pace) -> (f64, f64, f64) {
    match pace {
        Pace::Full => (2.0, 45.0, 14.0),
        Pace::Preview => (0.3, 6.0, 4.5),
    }
}

/// The band showing `t` seconds after the saver showed, if one is.
pub fn band(t: f64, pace: Pace) -> Option<Band> {
    let (first, every, glide) = shimmer_times(pace);
    if t < first {
        return None;
    }
    let cycle = ((t - first) / every).floor();
    let p = (t - first - cycle * every) / glide;
    if p >= 1.0 {
        return None;
    }
    let seed = cycle as u64;
    let eased = smooth(p);
    let travel = -0.4 + 1.8 * eased;
    // (Every other one goes the other way, each at a lean of its own)
    let center = if seed % 2 == 1 { 1.0 - travel } else { travel };
    Some(Band {
        center: center as f32,
        width: 0.3 + 0.12 * unit(seed * 7 + 1) as f32,
        slant: (unit(seed * 7 + 2) as f32 - 0.5) * 0.5,
        strength: (smooth((p * 5.0).min((1.0 - p) * 5.0))) as f32,
        hue: unit(seed * 7 + 3) as f32,
    })
}

/// How bright the band is across itself, `u` from one edge (0) to the other (1): soft at both.
pub fn band_profile(u: f32) -> f32 {
    (std::f32::consts::PI * u.clamp(0.0, 1.0)).sin().powi(2)
}

/// Seconds until the shimmer next changes: a frame's time while a band glides, else until the next one starts.
fn shimmer_next(t: f64, pace: Pace) -> f64 {
    let (first, every, glide) = shimmer_times(pace);
    if t < first {
        return first - t;
    }
    let into = (t - first).rem_euclid(every);
    if into < glide { 1.0 / 24.0 } else { every - into }
}

fn paint_band(ui: &mut Ui, rect: Rect, band: &Band) {
    const STRIPS: usize = 40;
    let (w, h) = (rect.width(), rect.height());
    let width = band.width * w;
    let left = rect.min.x + band.center * w - width / 2.0;
    let lean = band.slant * w / 2.0;
    let step = width / STRIPS as f32;
    for i in 0..STRIPS {
        let u = (i as f32 + 0.5) / STRIPS as f32;
        let level = MAX_LEVEL * band.strength * band_profile(u);
        if level < 0.004 {
            continue;
        }
        let [r, g, b] = fabric_ui::hsv_to_rgb((band.hue + u * 0.9).fract(), 0.85, level);
        let x0 = left + i as f32 * step;
        // (A hair wider than its share, so no line shows between strips)
        let x1 = x0 + step + 0.6;
        let (top, bottom) = (rect.min.y, rect.min.y + h);
        ui.paint_corners([vec2(x0 + lean, top), vec2(x1 + lean, top), vec2(x1 - lean, bottom), vec2(x0 - lean, bottom)], Color::rgb(r, g, b));
    }
}

// --- Drifting Stars -------------------------------------------------------------------------------

/// One star: where it is (shares of the screen, 0 to 1), how big (points, on a large screen), and how bright.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Star {
    pub at: Vec2,
    pub radius: f32,
    pub level: f32,
}

/// How many stars a screen this big shows: few, so it stays dark.
pub fn star_count(size: Vec2) -> usize {
    ((size.x * size.y / 30_000.0) as usize).clamp(10, 90)
}

/// Star `i`, `t` seconds after the saver showed: each lives a while, fading in and out as it drifts, then comes
/// back somewhere else, so no pixel is lit for long.
pub fn star(i: usize, t: f64, pace: Pace) -> Star {
    let seed = i as u64 * 1_000_003;
    let quick = if pace == Pace::Preview { 4.0 } else { 1.0 };
    let life = (16.0 + 22.0 * unit(seed)) / quick;
    let age = t + unit(seed + 1) * life;
    let cycle = (age / life).floor();
    let u = age / life - cycle;
    let born = seed.wrapping_add((cycle as u64).wrapping_mul(7919));
    let (x, y) = (unit(born + 2), unit(born + 3));
    let angle = unit(born + 4) * TAU;
    // (A share of the screen a second: slow enough to look still, never still)
    let speed = (0.003 + 0.007 * unit(born + 5)) * quick;
    let gone = speed * u * life;
    Star {
        at: vec2((x + angle.cos() * gone).rem_euclid(1.0) as f32, (y + angle.sin() * gone).rem_euclid(1.0) as f32),
        radius: 1.0 + 1.6 * unit(born + 6) as f32,
        level: MAX_LEVEL * (0.45 + 0.55 * unit(born + 7) as f32) * (std::f64::consts::PI * u).sin() as f32,
    }
}

// --- Drifting Clock -------------------------------------------------------------------------------

/// Where the clock is in the room it has (0 to 1 each way), and how bright, `t` seconds after the saver showed: it
/// wanders the whole screen over a quarter of an hour or so, never resting, and dims and brightens slowly.
pub fn clock(t: f64, pace: Pace) -> (Vec2, f32) {
    let (px, py, pl) = match pace {
        Pace::Full => (617.0, 853.0, 90.0),
        Pace::Preview => (23.0, 31.0, 9.0),
    };
    let x = 0.5 + 0.5 * (TAU * t / px + 0.3).sin();
    let y = 0.5 + 0.5 * (TAU * t / py + 1.1).sin();
    let level = 0.22 + 0.06 * (TAU * t / pl).sin();
    (vec2(x as f32, y as f32), level as f32)
}

// --- Drawing ----------------------------------------------------------------------------------------

/// Seconds until `saver` next changes `t` seconds after it showed; None when it never does.
pub fn next_frame(saver: Saver, t: f64, pace: Pace) -> Option<f64> {
    match saver {
        Saver::Shimmer => Some(shimmer_next(t, pace)),
        Saver::Stars => Some(1.0 / 12.0),
        Saver::Clock => Some(if pace == Pace::Preview { 1.0 / 15.0 } else { 1.0 / 8.0 }),
        Saver::Black => None,
    }
}

/// Draws `saver` filling `rect`, `t` seconds after it showed, and asks for its next frame when it moves (unless
/// `still`: a remote screen's preview).
pub fn paint(ui: &mut Ui, saver: Saver, rect: Rect, t: f64, pace: Pace, still: bool) {
    // (Nothing drawn past its edges: a band starts and ends off them)
    let ui = &mut ui.child_ui_clipped(rect, fabric_ui::Direction::Vertical);
    ui.paint_rect(rect, Color::BLACK, 0.0);
    // (Sizes as on a screen about 1600 points wide, smaller in the preview)
    let scale = (rect.width() / 1600.0).clamp(0.15, 3.0);
    match saver {
        Saver::Shimmer => {
            if let Some(band) = band(t, pace) {
                paint_band(ui, rect, &band);
            }
        }
        Saver::Stars => {
            for i in 0..star_count(rect.size()) {
                let s = star(i, t, pace);
                if s.level < 0.01 {
                    continue;
                }
                let r = (s.radius * scale).max(1.0);
                let at = rect.min + vec2(s.at.x * rect.width(), s.at.y * rect.height());
                ui.paint_rect(Rect::from_min_size(at - vec2(r, r), vec2(r * 2.0, r * 2.0)), Color::rgb(s.level * 0.85, s.level * 0.9, s.level), r);
            }
        }
        Saver::Clock => {
            let now = chrono::Local::now();
            let (place, level) = clock(t, pace);
            let time = ui.layout_text(&now.format("%H:%M").to_string(), (rect.height() * 0.12).max(10.0), None);
            let date = ui.layout_text(&now.format("%A, %-d %B").to_string(), (rect.height() * 0.03).max(6.0), None);
            let gap = time.size.y * 0.1;
            let size = vec2(time.size.x.max(date.size.x), time.size.y + gap + date.size.y);
            let room = (rect.size() - size).max(Vec2::ZERO);
            let at = rect.min + vec2(place.x * room.x, place.y * room.y);
            let grey = Color::rgb(level, level, level);
            ui.paint_galley(at + vec2((size.x - time.size.x) / 2.0, 0.0), &time, grey);
            ui.paint_galley(at + vec2((size.x - date.size.x) / 2.0, time.size.y + gap), &date, Color::rgb(level * 0.8, level * 0.8, level * 0.8));
        }
        Saver::Black => {}
    }
    if !still && let Some(next) = next_frame(saver, t, pace) {
        ui.request_repaint_after(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_band_glides_across_now_and_then_and_the_screen_is_black_between() {
        assert!(band(1.0, Pace::Full).is_none(), "black at first");
        let early = band(4.0, Pace::Full).unwrap();
        let later = band(10.0, Pace::Full).unwrap();
        assert!(later.center > early.center, "{early:?} then {later:?}");
        assert!(band(30.0, Pace::Full).is_none(), "black between bands");
        // The next goes back the other way
        let (a, b) = (band(49.0, Pace::Full).unwrap(), band(55.0, Pace::Full).unwrap());
        assert!(b.center < a.center);
        // It fades in and out, never flashing on
        assert!(band(2.01, Pace::Full).unwrap().strength < 0.05);
        assert!(band(15.99, Pace::Full).unwrap().strength < 0.05);
        assert!(band(9.0, Pace::Full).unwrap().strength > 0.9);
        assert_eq!(band_profile(0.0), 0.0);
        assert!(band_profile(0.5) > 0.99);
    }

    #[test]
    fn the_shimmer_asks_for_frames_only_while_a_band_moves() {
        assert_eq!(next_frame(Saver::Shimmer, 0.5, Pace::Full), Some(1.5));
        assert!(next_frame(Saver::Shimmer, 5.0, Pace::Full).unwrap() < 0.1);
        let wait = next_frame(Saver::Shimmer, 20.0, Pace::Full).unwrap();
        assert!((wait - 27.0).abs() < 1e-9, "until the next band: {wait}");
        assert_eq!(next_frame(Saver::Black, 5.0, Pace::Full), None, "pure black never draws again");
    }

    #[test]
    fn stars_stay_dim_drift_and_fade_out_before_showing_somewhere_else() {
        for i in 0..90 {
            for t in [0.0, 7.3, 61.0, 999.9] {
                let s = star(i, t, Pace::Full);
                assert!((0.0..=1.0).contains(&s.at.x) && (0.0..=1.0).contains(&s.at.y), "{s:?}");
                assert!((0.0..=MAX_LEVEL).contains(&s.level), "{s:?}");
            }
            let (a, b) = (star(i, 100.0, Pace::Full), star(i, 105.0, Pace::Full));
            assert_ne!(a.at, b.at, "star {i} moves");
        }
        // Over its life a star goes dark (it fades out, then shows elsewhere)
        let darkest = (0..4000).map(|n| star(3, n as f64 * 0.01, Pace::Full).level).fold(f32::MAX, f32::min);
        assert!(darkest < 0.02, "{darkest}");
        assert_eq!(star_count(vec2(300.0, 170.0)), 10);
        assert_eq!(star_count(vec2(3840.0, 2160.0)), 90);
    }

    #[test]
    fn the_clock_wanders_the_whole_screen_and_stays_dim() {
        let places: Vec<(Vec2, f32)> = (0..900).map(|n| clock(n as f64, Pace::Full)).collect();
        let xs = places.iter().map(|(p, _)| p.x);
        let (lo, hi) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max));
        assert!(hi - lo > 0.8, "across the screen in a quarter of an hour: {lo}..{hi}");
        assert!(places.windows(2).all(|w| w[0].0 != w[1].0), "never resting");
        assert!(places.iter().all(|(_, level)| *level <= 0.3 && *level > 0.1));
    }

    #[test]
    fn drawn_it_asks_for_its_next_frame_unless_still() {
        let mut h = fabric_ui::Harness::new_state(
            |ui, (saver, still): &mut (Saver, bool)| {
                let rect = ui.max_rect();
                let t = ui.ctx().input().time;
                paint(ui, *saver, rect, t, Pace::Preview, *still);
            },
            (Saver::Stars, false),
        );
        assert!(h.step().repaint_after.is_some_and(|s| s <= 0.1));
        h.state_mut().1 = true;
        assert_eq!(h.step().repaint_after, None, "a remote screen's preview stays still");
        *h.state_mut() = (Saver::Black, false);
        assert_eq!(h.step().repaint_after, None);
        *h.state_mut() = (Saver::Clock, false);
        assert!(h.step().repaint_after.is_some());
    }
}
