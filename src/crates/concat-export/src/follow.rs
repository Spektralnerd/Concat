// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A followed clip's place, frame by frame.
//!
//! The subject's path is measured by the host and cached in the project
//! folder (see `concat_vision::follow`); here it becomes the offsets that
//! keep the subject where it was when it was picked - or in the middle -
//! written as keys the engine already plays, one a frame. The clip's own
//! position and its keys are set aside while it follows, not lost: they are
//! what it shows again when the follow is taken off, and what the anchor is
//! worked out from.
//!
//! The picture never shows its edge for it: an offset that would is held at
//! the last one that does not, so a subject that walks out of reach is let
//! go of rather than followed into black. [`Follow::zoom`] is the room.

use std::path::Path;

use concat_project::model::{Clip, ClipKind, Follow, KeyProperty, MediaItem, Timeline};
use concat_vision::follow::{FollowKey, Spot, follow_file, place_at, read_path, smoothed};

use crate::{ExportClip, ExportKey};

/// Source read either side of what a clip shows, so a subject picked at the
/// clip's very edge is still among the frames measured.
const MARGIN: f64 = 0.25;

/// A straight line between keys.
const LINEAR: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// Source seconds at `at` (`0..=1` of the clip), through its speed curve.
pub fn source_at(clip: &Clip, at: f64) -> f64 {
    let at = at.clamp(0.0, 1.0);
    match clip
        .speed_curve
        .as_deref()
        .and_then(concat_project::speed::engine_curve)
    {
        Some(curve) => clip.source_start + clip.duration * curve.consumed(at),
        None => clip.source_start + clip.duration * at * clip.speed,
    }
}

/// What a clip's follow measures: its pick and the stretch of source around
/// what the clip shows, the pick always inside. The host's analysis and the
/// timeline both ask this, so they agree on the file.
pub fn measurement_of(clip: &Clip, follow: &Follow) -> FollowKey {
    let (first, last) = (source_at(clip, 0.0), source_at(clip, 1.0));
    let round = |seconds: f64| (seconds * 1000.0).round() / 1000.0;
    FollowKey {
        at: follow.at,
        x: follow.x,
        y: follow.y,
        size: follow.size,
        from: round((first.min(follow.at) - MARGIN).max(0.0)),
        to: round(last.max(follow.at) + MARGIN),
    }
}

/// The keys that keep `clip`'s subject in place over its length: `offsetX`
/// and `offsetY` a frame apart at `rate` frames a second, and `scale` too
/// when the follow zooms. `canvas` is the frame's size, `media` the
/// picture's.
pub fn follow_keys(
    clip: &Clip,
    follow: &Follow,
    path: &[Spot],
    canvas: (u32, u32),
    media: (u32, u32),
    rate: f64,
) -> Vec<ExportKey> {
    let path = smoothed(path, follow.smoothness);
    if path.is_empty() || canvas.0 == 0 || canvas.1 == 0 || media.0 == 0 || media.1 == 0 {
        return Vec::new();
    }
    let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
    let (mw, mh) = (f64::from(media.0), f64::from(media.1));
    let fit = (cw / mw).min(ch / mh);
    // The picture's size on the frame, as fractions of the frame, at a
    // scale.
    let size_at = |scale: f64| (mw * fit * scale / cw, mh * fit * scale / ch);
    let own = |property: KeyProperty, at: f64| {
        if clip.is_keyed(property) {
            clip.value_at(property, at)
        } else {
            clip.constant(property)
        }
    };
    let frames = ((clip.duration * rate.max(1.0)).round() as usize).clamp(2, 20_000);
    let moments: Vec<(f64, f64)> = (0..=frames)
        .map(|k| {
            let at = k as f64 / frames as f64;
            (at, source_at(clip, at))
        })
        .collect();
    // Where the subject was drawn when it was picked, before any following:
    // the place it is kept at. The moment of the clip nearest the pick.
    let anchor = if follow.centre {
        (0.0, 0.0)
    } else {
        let (at, _) = moments
            .iter()
            .min_by(|a, b| (a.1 - follow.at).abs().total_cmp(&(b.1 - follow.at).abs()))
            .copied()
            .unwrap_or((0.0, follow.at));
        let (pw, ph) = size_at(own(KeyProperty::Scale, at));
        (
            own(KeyProperty::OffsetX, at) + (follow.x - 0.5) * pw,
            own(KeyProperty::OffsetY, at) + (follow.y - 0.5) * ph,
        )
    };
    let zooms = (follow.zoom - 1.0).abs() > 1e-6;
    let mut keys = Vec::with_capacity(moments.len() * if zooms { 3 } else { 2 });
    for &(at, source) in &moments {
        let Some((x, y, _)) = place_at(&path, source) else {
            continue;
        };
        let scale = own(KeyProperty::Scale, at) * follow.zoom;
        let (pw, ph) = size_at(scale);
        // As far as the picture can go each way and still cover the frame.
        let room = |side: f64| ((side - 1.0) / 2.0).max(0.0);
        let offset_x = (anchor.0 - (x - 0.5) * pw).clamp(-room(pw), room(pw));
        let offset_y = (anchor.1 - (y - 0.5) * ph).clamp(-room(ph), room(ph));
        let key = |property: &str, value: f64| ExportKey {
            property: property.to_owned(),
            at,
            value,
            ease: LINEAR,
        };
        keys.push(key("offsetX", offset_x));
        keys.push(key("offsetY", offset_y));
        if zooms {
            keys.push(key("scale", scale));
        }
    }
    keys
}

/// A followed clip drawn following: its measured path, where there is one,
/// in place of its own position. A clip whose subject is not measured yet
/// is left as it is; the host is measuring it.
pub(crate) fn apply(
    out: &mut ExportClip,
    clip: &Clip,
    media: &MediaItem,
    timeline: &Timeline,
    project_dir: &Path,
) {
    let Some(follow) = clip.follow else {
        return;
    };
    let (Some(width), Some(height)) = (media.width, media.height) else {
        return;
    };
    if clip.kind != ClipKind::Video {
        return;
    }
    let file = follow_file(project_dir, &media.path, &measurement_of(clip, &follow));
    let Some(path) = read_path(&file) else {
        return;
    };
    let rate = if timeline.video.rate_den > 0 {
        timeline.video.rate_num as f64 / timeline.video.rate_den as f64
    } else {
        30.0
    };
    let keys = follow_keys(
        clip,
        &follow,
        &path,
        (timeline.video.width, timeline.video.height),
        (width, height),
        rate,
    );
    if keys.is_empty() {
        return;
    }
    let zooms = keys.iter().any(|key| key.property == "scale");
    out.animation.retain(|key| {
        key.property != "offsetX"
            && key.property != "offsetY"
            && !(zooms && key.property == "scale")
    });
    out.animation.extend(keys);
    // Keyed now: the engine reads the keys as absolute over a neutral base.
    out.offset_x = 0.0;
    out.offset_y = 0.0;
    if zooms {
        out.scale = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> Clip {
        let mut clip = Clip::default();
        clip.kind = ClipKind::Video;
        clip.duration = 1.0;
        clip.speed = 1.0;
        clip.source_start = 10.0;
        clip.scale = 1.0;
        clip
    }

    fn spot(at: f64, x: f64) -> Spot {
        Spot {
            at,
            x,
            y: 0.5,
            size: 0.2,
            sure: true,
        }
    }

    #[test]
    fn a_subject_is_kept_where_it_was_picked() {
        // A 16:9 picture filling a 9:16 frame's height: three times wider
        // than the frame and more.
        let mut clip = clip();
        clip.scale = (1920.0 / 1080.0) * (1920.0 / 1080.0);
        let follow = Follow {
            at: 10.0,
            x: 0.5,
            y: 0.5,
            smoothness: 0.0,
            zoom: 1.0,
            ..Follow::default()
        };
        // The subject drifts right by a tenth of the picture over the clip.
        let path = [spot(10.0, 0.5), spot(11.0, 0.6)];
        let keys = follow_keys(&clip, &follow, &path, (1080, 1920), (1920, 1080), 24.0);
        let last_x = keys
            .iter()
            .rev()
            .find(|key| key.property == "offsetX")
            .unwrap();
        assert!((last_x.at - 1.0).abs() < 1e-9);
        // The picture moves left by a tenth of its width on the frame.
        let pw = 1920.0 * (1080.0 / 1920.0) * clip.scale / 1080.0;
        assert!((last_x.value + 0.1 * pw).abs() < 1e-6, "{}", last_x.value);
        let first_x = keys.iter().find(|key| key.property == "offsetX").unwrap();
        assert!(first_x.value.abs() < 1e-9);
        // No room up or down at the picture's own height: held at zero.
        assert!(
            keys.iter()
                .filter(|key| key.property == "offsetY")
                .all(|key| key.value == 0.0)
        );
        assert!(keys.iter().all(|key| key.property != "scale"));
    }

    #[test]
    fn the_picture_never_shows_its_edge() {
        let mut clip = clip();
        clip.scale = 3.0;
        let follow = Follow {
            at: 10.0,
            x: 0.5,
            smoothness: 0.0,
            zoom: 1.0,
            centre: true,
            ..Follow::default()
        };
        let path = [spot(10.0, 0.5), spot(11.0, 1.0)];
        let keys = follow_keys(&clip, &follow, &path, (1080, 1080), (1080, 1080), 10.0);
        let worst = keys
            .iter()
            .filter(|key| key.property == "offsetX")
            .map(|key| key.value.abs())
            .fold(0.0, f64::max);
        assert!((worst - 1.0).abs() < 1e-9, "{worst}");
    }

    #[test]
    fn a_zoomed_follow_scales_and_the_pick_is_measured() {
        let clip = clip();
        let follow = Follow {
            at: 9.5,
            zoom: 1.5,
            ..Follow::default()
        };
        let keys = follow_keys(
            &clip,
            &follow,
            &[spot(9.5, 0.5)],
            (1000, 1000),
            (1000, 1000),
            4.0,
        );
        assert!(
            keys.iter()
                .filter(|key| key.property == "scale")
                .all(|key| (key.value - 1.5).abs() < 1e-9)
        );
        let key = measurement_of(&clip, &follow);
        assert_eq!((key.from, key.to), (9.25, 11.25));
    }
}
