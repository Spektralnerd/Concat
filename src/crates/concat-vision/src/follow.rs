// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Following a subject through a clip - a head, picked with a tap - so the
//! picture can be kept on it, the way an editor's track-and-lock keeps a
//! face where it was while the shot moves around it.
//!
//! The subject is a box around the picked point. Corners inside it are
//! followed from frame to frame by the stabilizer's own pyramidal flow
//! (see [`crate::stabilize::track`]), and the box moves by the one
//! similarity most of them agree on - RANSAC, so the background caught at
//! the box's edge is outvoted by the subject, the opposite of the
//! stabilizer, where the background outvotes it. Corners that drift out
//! are dropped and new ones found inside. From the picked frame the subject
//! is followed forwards to the end of the stretch and backwards to its
//! start.
//!
//! The measured path is cached in the project folder like the stabilizer's
//! movement, keyed by the file, the pick and the stretch, so a slider never
//! measures again; the picture's place is worked out from the path live
//! (see `concat_export::follow`). Plain arithmetic, no model.

use std::path::{Path, PathBuf};

use crate::stabilize::fit;
use crate::stabilize::track::{Gray, Pyramid};

/// Bumped when the measurement changes, so a path measured the old way is
/// measured again.
pub const FOLLOW_VERSION: u32 = 1;

/// One frame of a followed subject, in fractions of the picture: its
/// middle, `0..1` across and down, and its size, a fraction of the
/// picture's height. `sure` is false where too few tracks agreed to say,
/// and the place is the last one known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Source seconds.
    pub at: f64,
    /// Across, `0` the left edge.
    pub x: f64,
    /// Down, `0` the top.
    pub y: f64,
    /// The box's side, of the picture's height.
    pub size: f64,
    /// Measured rather than held.
    pub sure: bool,
}

/// A track agrees with the subject when it lands within this many pixels
/// of where the subject's movement sends it.
const AGREE: f64 = 1.5;
/// The fewest agreeing tracks that are an answer.
const MIN_AGREEING: usize = 5;
/// The most the box may grow or shrink from one frame to the next.
const MOST_ZOOM: f64 = 1.08;
/// A track whose way back lands further than this from its start, in
/// pixels, was lost.
const ROUND_TRIP: f32 = 0.8;

/// Follows a box through frames, one at a time, in whichever order they
/// are given.
pub struct Follower {
    previous: Option<Pyramid>,
    points: Vec<(f32, f32)>,
    centre: (f32, f32),
    half: f32,
    seeded: usize,
}

impl Follower {
    /// A follower of the box centred at `centre` with half-side `half`, in
    /// pixels of the frames it will be given.
    pub fn new(centre: (f32, f32), half: f32) -> Follower {
        Follower {
            previous: None,
            points: Vec::new(),
            centre,
            half: half.max(4.0),
            seeded: 0,
        }
    }

    /// Takes the next frame and says where the box is in it: its centre,
    /// its half-side, and whether the tracks said so or it is held.
    pub fn push(&mut self, image: Gray) -> ((f32, f32), f32, bool) {
        let next = Pyramid::of(image);
        let Some(previous) = self.previous.take() else {
            self.points = self.seed(&next, &[]);
            self.seeded = self.points.len();
            self.previous = Some(next);
            return (self.centre, self.half, true);
        };
        let (w, h) = (next.base().width as f64, next.base().height as f64);
        let normal = |p: (f32, f32)| {
            (
                (f64::from(p.0) + 0.5 - w / 2.0) / h,
                (f64::from(p.1) + 0.5 - h / 2.0) / h,
            )
        };
        let pixel = |p: (f64, f64)| {
            (
                (p.0 * h + w / 2.0 - 0.5) as f32,
                (p.1 * h + h / 2.0 - 0.5) as f32,
            )
        };
        let tracked: Vec<((f32, f32), (f32, f32))> = self
            .points
            .iter()
            .filter_map(|&from| {
                let to = previous.flow(&next, from)?;
                let back = next.flow(&previous, to)?;
                ((back.0 - from.0).powi(2) + (back.1 - from.1).powi(2) <= ROUND_TRIP * ROUND_TRIP)
                    .then_some((from, to))
            })
            .collect();
        let pairs: Vec<fit::Pair> = tracked
            .iter()
            .map(|&(from, to)| (normal(from), normal(to)))
            .collect();
        let least = MIN_AGREEING.max(tracked.len() / 3);
        let robust = fit::ransac(&pairs, AGREE / h, least);
        let sure = robust.is_some();
        let mut survivors = Vec::new();
        if let Some(robust) = robust {
            let s = robust.similarity;
            let zoom = (s.a.hypot(s.b)).clamp(1.0 / MOST_ZOOM, MOST_ZOOM);
            let centre = pixel(s.apply(normal(self.centre)));
            self.centre = (
                centre.0.clamp(0.0, w as f32 - 1.0),
                centre.1.clamp(0.0, h as f32 - 1.0),
            );
            self.half = (self.half * zoom as f32).clamp(4.0, (h as f32) * 0.45);
            let reach = self.half * 1.3;
            survivors = tracked
                .iter()
                .zip(&robust.inliers)
                .filter(|(_, inlier)| **inlier)
                .map(|((_, to), _)| *to)
                .filter(|to| {
                    (to.0 - self.centre.0).abs() <= reach && (to.1 - self.centre.1).abs() <= reach
                })
                .collect();
        }
        // Topped up when half of what was found has gone, and found afresh
        // when the subject was lost.
        if survivors.len() < (self.seeded / 2).max(8) {
            let fresh = self.seed(&next, &survivors);
            survivors.extend(fresh);
            self.seeded = self.seeded.max(survivors.len());
        }
        self.points = survivors;
        self.previous = Some(next);
        (self.centre, self.half, sure)
    }

    /// Corners inside the box, none nearer than a few pixels to `taken`.
    fn seed(&self, pyramid: &Pyramid, taken: &[(f32, f32)]) -> Vec<(f32, f32)> {
        let cell = ((self.half / 3.0) as usize).clamp(6, 40);
        let (cx, cy, r) = (self.centre.0, self.centre.1, self.half);
        pyramid
            .corners(cell, 3, 3.0, taken)
            .into_iter()
            .filter(|p| (p.0 - cx).abs() <= r && (p.1 - cy).abs() <= r)
            .collect()
    }
}

/// The box followed through `frames` from the one at `start`, where it is
/// centred at `centre` with half-side `half` (pixels): forwards to the end,
/// then backwards from the start to the beginning. One answer per frame,
/// in the frames' order.
pub fn follow(
    frames: &[Gray],
    start: usize,
    centre: (f32, f32),
    half: f32,
) -> Vec<((f32, f32), f32, bool)> {
    if frames.is_empty() {
        return Vec::new();
    }
    let start = start.min(frames.len() - 1);
    let mut out = vec![(centre, half, false); frames.len()];
    let mut ahead = Follower::new(centre, half);
    for (i, frame) in frames.iter().enumerate().skip(start) {
        out[i] = ahead.push(frame.clone());
    }
    let mut behind = Follower::new(centre, half);
    for i in (0..=start).rev() {
        let got = behind.push(frames[i].clone());
        if i != start {
            out[i] = got;
        }
    }
    out
}

/// The path, eased: each place the average of those around it within about
/// `smoothness` × three quarters of a second, weighted by a bell, held
/// places counting little. At no smoothness the places are as measured,
/// held ones drawn straight between the measured either side.
pub fn smoothed(spots: &[Spot], smoothness: f64) -> Vec<Spot> {
    if spots.is_empty() {
        return Vec::new();
    }
    let sure: Vec<&Spot> = spots.iter().filter(|spot| spot.sure).collect();
    // Held places drawn between their measured neighbours first.
    let filled: Vec<Spot> = if sure.is_empty() {
        spots.to_vec()
    } else {
        spots
            .iter()
            .map(|spot| {
                if spot.sure {
                    return *spot;
                }
                match place_in(&sure, spot.at) {
                    Some((x, y, size)) => Spot {
                        x,
                        y,
                        size,
                        ..*spot
                    },
                    None => *spot,
                }
            })
            .collect()
    };
    let sigma = smoothness.clamp(0.0, 1.0) * 0.75;
    if sigma < 1e-3 {
        return filled;
    }
    filled
        .iter()
        .map(|spot| {
            let (mut sx, mut sy, mut ss, mut sw) = (0.0, 0.0, 0.0, 0.0);
            for other in &filled {
                let d = (other.at - spot.at) / sigma;
                if d.abs() > 3.0 {
                    continue;
                }
                let weight = (-0.5 * d * d).exp() * if other.sure { 1.0 } else { 0.15 };
                sx += other.x * weight;
                sy += other.y * weight;
                ss += other.size * weight;
                sw += weight;
            }
            if sw <= 0.0 {
                return *spot;
            }
            Spot {
                x: sx / sw,
                y: sy / sw,
                size: ss / sw,
                ..*spot
            }
        })
        .collect()
}

/// Where the path has the subject at source second `at`, straight between
/// the frames either side, the end ones held past the ends.
pub fn place_at(spots: &[Spot], at: f64) -> Option<(f64, f64, f64)> {
    let all: Vec<&Spot> = spots.iter().collect();
    place_in(&all, at)
}

fn place_in(spots: &[&Spot], at: f64) -> Option<(f64, f64, f64)> {
    let first = spots.first()?;
    let last = spots.last()?;
    if at <= first.at {
        return Some((first.x, first.y, first.size));
    }
    if at >= last.at {
        return Some((last.x, last.y, last.size));
    }
    let i = spots.partition_point(|spot| spot.at <= at).max(1);
    let (a, b) = (spots[i - 1], spots[i]);
    let span = (b.at - a.at).max(1e-9);
    let f = ((at - a.at) / span).clamp(0.0, 1.0);
    Some((
        a.x + (b.x - a.x) * f,
        a.y + (b.y - a.y) * f,
        a.size + (b.size - a.size) * f,
    ))
}

/// What a measurement is of: the pick and the stretch of source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FollowKey {
    /// The source second the subject was picked at.
    pub at: f64,
    /// Its middle there, fractions of the picture.
    pub x: f64,
    /// Down.
    pub y: f64,
    /// The box's side, of the picture's height.
    pub size: f64,
    /// The stretch of source measured, seconds.
    pub from: f64,
    /// Its end.
    pub to: f64,
}

impl FollowKey {
    fn text(&self) -> String {
        format!(
            "{:.4} {:.4} {:.4} {:.4} {:.3} {:.3}",
            self.at, self.x, self.y, self.size, self.from, self.to
        )
    }
}

/// Where the path measured for `key` in `media_path` is kept.
pub fn follow_file(project: &Path, media_path: &str, key: &FollowKey) -> PathBuf {
    project.join("cache").join("follow").join(format!(
        "{:016x}-{:016x}-v{FOLLOW_VERSION}",
        crate::store::fnv1a(media_path.as_bytes()),
        crate::store::fnv1a(key.text().as_bytes())
    ))
}

/// The path kept in `file`, or `None` when it is not there or does not
/// read.
pub fn read_path(file: &Path) -> Option<Vec<Spot>> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    if lines.next()? != format!("follow v{FOLLOW_VERSION}") {
        return None;
    }
    let mut spots = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 5 {
            continue;
        }
        let number = |i: usize| parts[i].parse::<f64>().ok().filter(|v| v.is_finite());
        spots.push(Spot {
            at: number(0)?,
            x: number(1)?,
            y: number(2)?,
            size: number(3)?,
            sure: parts[4] == "s",
        });
    }
    (!spots.is_empty()).then_some(spots)
}

/// Keeps `spots` in `file`, written aside and moved into place so a reader
/// never sees half of it.
pub fn write_path(file: &Path, spots: &[Spot]) -> Result<(), String> {
    let mut text = format!("follow v{FOLLOW_VERSION}\n");
    for spot in spots {
        text.push_str(&format!(
            "{:.5} {:.6} {:.6} {:.6} {}\n",
            spot.at,
            spot.x,
            spot.y,
            spot.size,
            if spot.sure { "s" } else { "h" }
        ));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    let aside = file.with_extension("part");
    std::fs::write(&aside, text).map_err(|error| format!("{}: {error}", aside.display()))?;
    std::fs::rename(&aside, file).map_err(|error| format!("{}: {error}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A textured square on a quiet ground, the square at `(x, y)`; grey
    /// levels `0..=255`, as decoded frames have.
    fn picture(w: usize, h: usize, x: f32, y: f32) -> Gray {
        let mut image = Gray::filled(w, h, 0.0);
        for j in 0..h {
            for i in 0..w {
                // The ground: slow stripes, little to hold a corner.
                let mut v = 0.3 + 0.05 * ((i as f32) * 0.05).sin();
                let (dx, dy) = (i as f32 - x, j as f32 - y);
                if dx.abs() < 20.0 && dy.abs() < 20.0 {
                    // The subject: a checker with a blob, plenty of corners.
                    let check = ((dx + 40.0) as i32 / 5 + (dy + 40.0) as i32 / 5) % 2;
                    v = if check == 0 { 0.85 } else { 0.15 };
                    v += 0.1 * ((dx * 0.7).sin() * (dy * 0.5).cos());
                }
                image.data[j * w + i] = v * 255.0;
            }
        }
        image
    }

    #[test]
    fn a_moving_square_is_followed_both_ways() {
        let (w, h) = (160, 120);
        let at = |k: usize| (50.0 + 3.0 * k as f32, 55.0 + 1.0 * k as f32);
        let frames: Vec<Gray> = (0..12).map(|k| picture(w, h, at(k).0, at(k).1)).collect();
        let start = 5;
        let got = follow(&frames, start, at(start), 14.0);
        assert_eq!(got.len(), frames.len());
        for (k, (centre, _, _)) in got.iter().enumerate() {
            let want = at(k);
            let off = ((centre.0 - want.0).powi(2) + (centre.1 - want.1).powi(2)).sqrt();
            assert!(off < 2.5, "frame {k}: at {centre:?}, wanted {want:?}");
        }
    }

    #[test]
    fn held_places_are_drawn_between_measured_ones() {
        let spot = |at: f64, x: f64, sure: bool| Spot {
            at,
            x,
            y: 0.5,
            size: 0.2,
            sure,
        };
        let path = [
            spot(0.0, 0.2, true),
            spot(0.1, 0.9, false),
            spot(0.2, 0.4, true),
        ];
        let eased = smoothed(&path, 0.0);
        assert!((eased[1].x - 0.3).abs() < 1e-9, "{:?}", eased[1]);
        assert_eq!(place_at(&eased, -1.0), Some((0.2, 0.5, 0.2)));
        let (x, _, _) = place_at(&eased, 0.15).unwrap();
        assert!((x - 0.35).abs() < 1e-9);
    }

    #[test]
    fn smoothing_calms_a_jitter() {
        let path: Vec<Spot> = (0..48)
            .map(|k| Spot {
                at: k as f64 / 24.0,
                x: 0.5 + if k % 2 == 0 { 0.02 } else { -0.02 },
                y: 0.5,
                size: 0.2,
                sure: true,
            })
            .collect();
        let eased = smoothed(&path, 0.5);
        let worst = eased[10..38]
            .iter()
            .map(|spot| (spot.x - 0.5).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.002, "{worst}");
    }

    #[test]
    fn a_path_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("concat-follow-{}", std::process::id()));
        let key = FollowKey {
            at: 1.5,
            x: 0.4,
            y: 0.3,
            size: 0.18,
            from: 0.0,
            to: 3.0,
        };
        let file = follow_file(&dir, "/films/a.mp4", &key);
        let path = vec![
            Spot {
                at: 0.0,
                x: 0.4,
                y: 0.3,
                size: 0.18,
                sure: true,
            },
            Spot {
                at: 0.04,
                x: 0.41,
                y: 0.31,
                size: 0.18,
                sure: false,
            },
        ];
        write_path(&file, &path).unwrap();
        let back = read_path(&file).unwrap();
        assert_eq!(back.len(), 2);
        assert!(!back[1].sure);
        assert!((back[1].x - 0.41).abs() < 1e-6);
        let other = follow_file(&dir, "/films/a.mp4", &FollowKey { x: 0.5, ..key });
        assert_ne!(file, other);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
