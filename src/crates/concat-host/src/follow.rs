// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Measuring where a followed clip's subject goes.
//!
//! A clip that follows a subject - a head picked on the monitor - needs the
//! subject's path through the stretch of source it shows. This is the job
//! that measures it: the media decoded small and grey over the stretch,
//! the subject's box followed from the picked frame forwards to the end and
//! backwards to the start (see `concat_vision::follow`), and the path
//! written to the project folder's cache. The frames before the pick are
//! kept for the way back; those after it are followed as they come, so a
//! pick near the start - the usual - keeps almost nothing in memory.
//!
//! Nothing here is the picture's place. That is worked out from the path
//! whenever the timeline is built (`concat_export::follow`), from the
//! clip's own settings, so a slider never runs this again; a new pick or a
//! trim does.
//!
//! One job at a time through a [`SingleFlight`], like the stabilizer's, and
//! guarded by a [`Tripwire`] so footage the app died measuring is not
//! measured again by itself on the next open.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use concat_core::time::Rational;
use concat_media::{DecodeOptions, Decoder, FrameSource};
use concat_project::model::{ClipKind, Project};
use concat_vision::follow::{FollowKey, Follower, Spot, follow_file, write_path};
use concat_vision::stabilize::ANALYSIS_SIDE;
use concat_vision::stabilize::track::Gray;

use crate::jobs::{SingleFlight, Tripwire};

/// One clip's measurement: its media, and its pick and stretch.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowRequest {
    /// The project folder the path is cached under.
    pub project: PathBuf,
    /// The clip that asked.
    pub clip_id: String,
    /// The media file to measure.
    pub media_path: String,
    /// The media's picture size, when the document knows it.
    pub media_size: Option<(u32, u32)>,
    /// The pick and the stretch.
    pub key: FollowKey,
}

/// The analysis service: the one-job slot.
pub struct Followers {
    gate: Arc<SingleFlight>,
}

impl Default for Followers {
    fn default() -> Self {
        Followers::new()
    }
}

impl Followers {
    /// A service with nothing running.
    pub fn new() -> Followers {
        Followers {
            gate: Arc::new(SingleFlight::new()),
        }
    }

    /// Whether an analysis is running.
    pub fn is_busy(&self) -> bool {
        self.gate.is_busy()
    }

    /// Asks the running analysis to stop after the frame in hand.
    pub fn cancel(&self) {
        self.gate.cancel();
    }

    /// What the active timeline's followed clips need measured, one request
    /// a clip, in the timeline's order.
    pub fn requests(project: &Project, project_dir: &Path) -> Vec<FollowRequest> {
        project
            .active()
            .clips
            .iter()
            .filter(|clip| clip.kind == ClipKind::Video)
            .filter_map(|clip| {
                let follow = clip.follow?;
                let media = project.media_by_id(&clip.media_id)?;
                Some(FollowRequest {
                    project: project_dir.to_path_buf(),
                    clip_id: clip.id.clone(),
                    media_path: media.path.clone(),
                    media_size: media.width.zip(media.height),
                    key: concat_export::follow::measurement_of(clip, &follow),
                })
            })
            .collect()
    }

    /// Where `request`'s path is kept.
    pub fn file(request: &FollowRequest) -> PathBuf {
        follow_file(&request.project, &request.media_path, &request.key)
    }

    /// Whether `request`'s path is measured already.
    pub fn measured(request: &FollowRequest) -> bool {
        Self::file(request).is_file()
    }

    /// The folder the tripwire for `request` lives in: one per
    /// measurement, beside its path.
    fn wire_dir(request: &FollowRequest) -> PathBuf {
        Self::file(request).with_extension("wire")
    }

    /// Whether the app died measuring `request` last time, so it is not to
    /// be measured again by itself. See [`Tripwire`].
    pub fn tripped(request: &FollowRequest) -> bool {
        Tripwire::tripped(&Self::wire_dir(request))
    }

    /// Lets a measurement the app died in be tried again, as asked.
    pub fn untrip(request: &FollowRequest) {
        Tripwire::clear(&Self::wire_dir(request));
    }

    /// Measures `request`'s path. Blocks for the whole run, so run it on
    /// its own thread; `progress` is told `0..=1` of the stretch as it
    /// goes. Returns how many frames were measured.
    pub fn analyse(
        &self,
        request: &FollowRequest,
        progress: &mut dyn FnMut(f32),
    ) -> Result<usize, String> {
        let job = self.gate.begin("follow analysis")?;
        let wire_dir = Self::wire_dir(request);
        let _wire = Tripwire::arm(&wire_dir);
        let size = analysis_size(request)?;
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let key = request.key;
        let span = (key.to - key.from).max(1e-3);
        progress(0.0);
        let options = DecodeOptions::default()
            .starting_at(Rational::approximate(key.from).unwrap_or(Rational::ZERO))
            .scaled_to(size.0, size.1);
        let mut decoder = Decoder::open(&request.media_path, &options)
            .map_err(|error| format!("{}: {error}", request.media_path))?;
        let centre = ((key.x * w - 0.5) as f32, (key.y * h - 0.5) as f32);
        let half = (key.size * h / 2.0) as f32;
        // The frames up to the pick, kept for the way back; and the way
        // forwards, followed as the frames come.
        let mut before: Vec<(f64, Gray)> = Vec::new();
        let mut ahead: Option<Follower> = None;
        let mut spots: Vec<Spot> = Vec::new();
        let spot = |at: f64, (c, half, sure): ((f32, f32), f32, bool)| Spot {
            at,
            x: (f64::from(c.0) + 0.5) / w,
            y: (f64::from(c.1) + 0.5) / h,
            size: 2.0 * f64::from(half) / h,
            sure,
        };
        let mut previous_at = f64::NEG_INFINITY;
        loop {
            if job.cancelled() {
                return Err("follow analysis cancelled".to_owned());
            }
            let Some(frame) = decoder.next_frame().map_err(|error| error.to_string())? else {
                break;
            };
            let at = decoder
                .position()
                .map(|position| position.as_f64())
                .unwrap_or(previous_at.max(key.from) + 1.0 / 30.0);
            previous_at = at;
            if at < key.from - 0.05 {
                continue;
            }
            let gray = Gray::of_frame(&frame);
            match ahead.as_mut() {
                Some(follower) => spots.push(spot(at, follower.push(gray))),
                // The pick is the first frame at or past its moment.
                None if at + 0.5 / 30.0 >= key.at => {
                    let mut follower = Follower::new(centre, half);
                    spots.push(spot(at, follower.push(gray.clone())));
                    before.push((at, gray));
                    ahead = Some(follower);
                }
                None => before.push((at, gray)),
            }
            progress((((at - key.from) / span).clamp(0.0, 1.0) * 0.9) as f32);
            if at >= key.to {
                break;
            }
        }
        // The way back, from the pick to the start.
        if let Some((_, last)) = before.last() {
            let mut behind = Follower::new(centre, half);
            behind.push(last.clone());
            let mut back: Vec<Spot> = Vec::new();
            for (at, gray) in before.iter().rev().skip(1) {
                if job.cancelled() {
                    return Err("follow analysis cancelled".to_owned());
                }
                back.push(spot(*at, behind.push(gray.clone())));
            }
            back.reverse();
            back.extend(spots);
            spots = back;
        }
        if spots.is_empty() {
            return Err(format!("{}: nothing to follow there", request.media_path));
        }
        write_path(&Self::file(request), &spots)?;
        Tripwire::clear(&wire_dir);
        let _ = std::fs::remove_dir(&wire_dir);
        progress(1.0);
        Ok(spots.len())
    }
}

/// The size the analysis decodes at: the stabilizer's, its longest side
/// [`ANALYSIS_SIDE`] or the media's own when smaller, even on both sides.
fn analysis_size(request: &FollowRequest) -> Result<(u32, u32), String> {
    let (width, height) = match request.media_size.filter(|(w, h)| *w > 0 && *h > 0) {
        Some(size) => size,
        None => {
            let decoder =
                Decoder::open(&request.media_path, &DecodeOptions::default().limited_to(1))
                    .map_err(|error| format!("{}: {error}", request.media_path))?;
            (decoder.width(), decoder.height())
        }
    };
    if width == 0 || height == 0 {
        return Err(format!("{}: no picture to follow in", request.media_path));
    }
    let longest = width.max(height);
    let scale = (f64::from(ANALYSIS_SIDE) / f64::from(longest)).min(1.0);
    let even = |side: u32| (((f64::from(side) * scale).round() as u32).max(16)) & !1;
    Ok((even(width), even(height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_analysis_size_keeps_the_aspect() {
        let request = |size| FollowRequest {
            project: PathBuf::new(),
            clip_id: String::new(),
            media_path: String::new(),
            media_size: Some(size),
            key: FollowKey {
                at: 0.0,
                x: 0.5,
                y: 0.5,
                size: 0.2,
                from: 0.0,
                to: 1.0,
            },
        };
        assert_eq!(analysis_size(&request((1480, 1080))), Ok((480, 350)));
        assert_eq!(analysis_size(&request((320, 240))), Ok((320, 240)));
    }
}
