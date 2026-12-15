// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Spektralnerd (fork of jub0t/Concat)

//! Fork: what acts on a clip, gathered in one place.
//!
//! A clip's picture and sound are set in a dozen places - its keys, its
//! chain, its speed and smooth copy, a follow, a cutout, its mask, the
//! transitions on its cuts and the layers over it - and each has a sheet of
//! its own. [`touches`] lists them for one clip, in the order the phone's
//! "On the clip" sheet shows them, so what moves the picture sideways, or
//! slows it, or lays a look over it, is seen at once and reached from there.

use crate::model::{Clip, ClipKind, KeyProperty, Timeline};
use crate::reveal;

/// One thing acting on a clip.
#[derive(Clone, Debug, PartialEq)]
pub enum Touch {
    /// A property ridden by keys.
    Keys {
        /// The property.
        property: KeyProperty,
        /// How many keys.
        count: usize,
        /// Its value at the first key.
        first: f64,
        /// Its value at the last key.
        last: f64,
    },
    /// Drawn see-through throughout, at this opacity - a layer's strength.
    Opacity(f64),
    /// Mirrored.
    Flip {
        /// Left for right.
        across: bool,
        /// Top for bottom.
        down: bool,
    },
    /// Laid over what is beneath it by a blend other than the normal one.
    Blend(String),
    /// Cropped.
    Crop,
    /// Steadied.
    Stabilize,
    /// Following a head.
    Follow {
        /// The zoom it follows at.
        zoom: f64,
    },
    /// Its background removed.
    Cutout,
    /// Shown through this many masks.
    Masks(usize),
    /// Played faster or slower, or on a curve.
    Speed {
        /// Its speed.
        speed: f64,
        /// Played on a speed curve.
        curve: bool,
    },
    /// Shown from a smooth slow motion copy.
    Smooth {
        /// How many times the frames.
        factor: u32,
        /// How the frames between were made.
        method: String,
    },
    /// Shown from an enhanced copy.
    Enhanced,
    /// Moving on its own.
    Motion {
        /// A move in.
        enter: bool,
        /// A move out.
        exit: bool,
        /// A move round, over and over.
        cycle: bool,
    },
    /// A link of its picture chain.
    Effect {
        /// Its place in the chain.
        index: usize,
        /// The package, by id.
        id: String,
        /// Whether it is on.
        on: bool,
        /// Whether a knob of it is keyed.
        keyed: bool,
    },
    /// Fading in or out.
    Fades {
        /// Seconds of fade in.
        fade_in: f64,
        /// Seconds of fade out.
        fade_out: f64,
    },
    /// Its sound silenced.
    Muted,
    /// Its sound at another level throughout.
    Volume(f64),
    /// A link of its sound's chain.
    AudioEffect {
        /// Its place in the chain.
        index: usize,
        /// The package, by id.
        id: String,
        /// Whether it is on.
        on: bool,
    },
    /// A voice mix on its sound.
    Voice,
    /// The transition tied to the cut into it.
    TransitionIn {
        /// The package, by id.
        id: String,
    },
    /// A transition placed as a clip on a lane above.
    TransitionClip {
        /// The transition's clip.
        clip: String,
        /// Its package, by id.
        id: String,
        /// Where on the clip it lies.
        at: Edge,
    },
    /// A layer on a lane above running over some of it.
    Layer {
        /// The layer's clip.
        clip: String,
        /// Its chain, by package id.
        ids: Vec<String>,
    },
    /// Its Freisteller, laid before its cut: how many clips.
    Freisteller(usize),
}

/// Where on a clip a placed transition lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Over the cut into it.
    Start,
    /// Over the cut out of it.
    End,
    /// Over neither: within it.
    Within,
}

/// Everything acting on `clip` on `timeline`, in the sheet's order: its
/// keys, how it is drawn, what is done to its footage and time, its chain,
/// its sound, then what reaches it from outside - transitions, the layers
/// over it - and its Freisteller.
pub fn touches(timeline: &Timeline, clip: &Clip) -> Vec<Touch> {
    let mut out = Vec::new();
    let picture = matches!(
        clip.kind,
        ClipKind::Video | ClipKind::Image | ClipKind::Text | ClipKind::Shape
    );
    let sound = matches!(clip.kind, ClipKind::Video | ClipKind::Audio);
    for property in [
        KeyProperty::OffsetX,
        KeyProperty::OffsetY,
        KeyProperty::Scale,
        KeyProperty::Rotation,
        KeyProperty::Opacity,
        KeyProperty::Volume,
    ] {
        let mut keys: Vec<_> = clip
            .keys
            .iter()
            .filter(|key| key.property == property)
            .collect();
        if keys.is_empty() {
            continue;
        }
        keys.sort_by(|a, b| a.at.total_cmp(&b.at));
        out.push(Touch::Keys {
            property,
            count: keys.len(),
            first: keys[0].value,
            last: keys[keys.len() - 1].value,
        });
    }
    // A layer's opacity is its strength.
    let layer = matches!(clip.kind, ClipKind::Layer | ClipKind::Transition);
    if (picture || layer) && !clip.is_keyed(KeyProperty::Opacity) && clip.opacity < 0.999 {
        out.push(Touch::Opacity(clip.opacity));
    }
    if picture {
        if clip.flip_h || clip.flip_v {
            out.push(Touch::Flip {
                across: clip.flip_h,
                down: clip.flip_v,
            });
        }
        if !clip.blend.is_empty() && clip.blend != "normal" {
            out.push(Touch::Blend(clip.blend.clone()));
        }
        if clip.crop.is_some() {
            out.push(Touch::Crop);
        }
    }
    if clip.stabilize.is_some() {
        out.push(Touch::Stabilize);
    }
    if let Some(follow) = clip.follow {
        out.push(Touch::Follow { zoom: follow.zoom });
    }
    if clip.cutout.is_some() {
        out.push(Touch::Cutout);
    }
    if !clip.masks.is_empty() {
        out.push(Touch::Masks(clip.masks.len()));
    }
    let curve = clip
        .speed_curve
        .as_ref()
        .is_some_and(|points| !points.is_empty());
    if (clip.speed - 1.0).abs() > 1e-6 || curve {
        out.push(Touch::Speed {
            speed: clip.speed,
            curve,
        });
    }
    if let Some(smooth) = clip.smooth.as_ref().filter(|smooth| smooth.on) {
        out.push(Touch::Smooth {
            factor: smooth.factor,
            method: smooth.method.clone(),
        });
    }
    if clip.enhanced.as_ref().is_some_and(|link| link.on) {
        out.push(Touch::Enhanced);
    }
    if let Some(motion) = &clip.motion {
        let (enter, exit, cycle) = (
            motion.enter.is_some(),
            motion.exit.is_some(),
            motion.cycle.is_some(),
        );
        if enter || exit || cycle {
            out.push(Touch::Motion { enter, exit, cycle });
        }
    }
    for (index, link) in clip.video_effects.iter().enumerate() {
        out.push(Touch::Effect {
            index,
            id: link.id.clone(),
            on: link.enabled,
            keyed: link.keys.values().any(|keys| !keys.is_empty()),
        });
    }
    if clip.fade_in > 0.0 || clip.fade_out > 0.0 {
        out.push(Touch::Fades {
            fade_in: clip.fade_in,
            fade_out: clip.fade_out,
        });
    }
    if sound {
        if clip.muted == Some(true) {
            out.push(Touch::Muted);
        } else if !clip.is_keyed(KeyProperty::Volume) && (clip.volume - 1.0).abs() > 1e-6 {
            out.push(Touch::Volume(clip.volume));
        }
        for (index, link) in clip.filters.iter().enumerate() {
            out.push(Touch::AudioEffect {
                index,
                id: link.id.clone(),
                on: link.enabled,
            });
        }
        if clip.voice.is_some() {
            out.push(Touch::Voice);
        }
    }
    if let Some(transition) = &clip.transition_in {
        out.push(Touch::TransitionIn {
            id: transition.id.clone(),
        });
    }
    // What reaches it from the lanes above, for as long as it overlaps it:
    // a lane is drawn over every lane before it.
    let lane = timeline
        .tracks
        .iter()
        .position(|track| track.id == clip.track_id);
    let half = 0.5 / timeline.video.rate().max(1.0);
    let end = clip.start + clip.duration;
    for other in timeline.clips.iter().map(|other| other.as_ref()) {
        if other.id == clip.id || !matches!(other.kind, ClipKind::Transition | ClipKind::Layer) {
            continue;
        }
        let Some(other_lane) = timeline
            .tracks
            .iter()
            .position(|track| track.id == other.track_id)
        else {
            continue;
        };
        if lane.is_some_and(|lane| other_lane <= lane) {
            continue;
        }
        let other_end = other.start + other.duration;
        if other.start >= end - half || other_end <= clip.start + half {
            continue;
        }
        if other.kind == ClipKind::Transition {
            let at = if other.start <= clip.start + half {
                Edge::Start
            } else if other_end >= end - half {
                Edge::End
            } else {
                Edge::Within
            };
            out.push(Touch::TransitionClip {
                clip: other.id.clone(),
                id: other
                    .video_effects
                    .first()
                    .map(|link| link.id.clone())
                    .unwrap_or_default(),
                at,
            });
        } else {
            out.push(Touch::Layer {
                clip: other.id.clone(),
                ids: other
                    .video_effects
                    .iter()
                    .map(|link| link.id.clone())
                    .collect(),
            });
        }
    }
    let parts = reveal::parts_of(timeline, clip).len();
    if parts > 0 {
        out.push(Touch::Freisteller(parts));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Edge, Touch, touches};
    use crate::editor::Editor;
    use crate::model::KeyProperty;

    fn editor(clips: Vec<Value>) -> Editor {
        let tracks: Vec<Value> = ["T1", "T2", "T3", "T4"]
            .iter()
            .map(|id| json!({"id": id, "muted": false, "visible": true}))
            .collect();
        let video = json!({"width": 1080, "height": 2400, "rateNum": 24, "rateDen": 1});
        let document = json!({
            "version": 2, "concat": "0.1.0", "name": "Overview", "fonts": [],
            "media": [{
                "id": "m1", "kind": "video", "name": "film.mkv", "path": "/film.mkv",
                "duration": 6000.0, "width": 1480, "height": 1080,
                "frameRate": 24.0, "frameRateFraction": "24/1", "hasAudio": true, "videoCodec": "h264"
            }],
            "video": video, "tracks": tracks, "clips": clips,
            "activeTimelineId": "TL1",
            "timelines": [{"id": "TL1", "name": "Timeline 1", "tracks": tracks, "video": video, "clips": clips}],
        });
        Editor::from_document(&document).expect("the document opens")
    }

    fn picture(id: &str, track: &str, start: f64, duration: f64) -> Value {
        json!({
            "id": id, "kind": "video", "mediaId": "m1", "name": id, "trackId": track,
            "start": start, "duration": duration, "sourceStart": 100.0, "speed": 1.0,
            "scale": 3.0, "offsetX": 0.0, "offsetY": 0.0, "rotation": 0.0,
            "opacity": 1.0, "volume": 1.0, "fadeIn": 0.0, "fadeOut": 0.0,
            "preservePitch": true, "filters": [], "videoEffects": [], "keys": []
        })
    }

    fn placed(id: &str, kind: &str, track: &str, start: f64, duration: f64, effect: &str) -> Value {
        json!({
            "id": id, "kind": kind, "mediaId": "", "name": id, "trackId": track,
            "start": start, "duration": duration, "sourceStart": 0.0, "speed": 1.0,
            "scale": 1.0, "offsetX": 0.0, "offsetY": 0.0, "rotation": 0.0,
            "opacity": 1.0, "volume": 1.0, "fadeIn": 0.0, "fadeOut": 0.0,
            "preservePitch": true, "filters": [], "keys": [],
            "videoEffects": [{"enabled": true, "id": effect, "params": {}}]
        })
    }

    #[test]
    fn a_plain_clip_has_nothing_on_it() {
        let editor = editor(vec![picture("c1", "T2", 1.0, 2.0)]);
        let timeline = editor.project().active();
        assert_eq!(touches(timeline, timeline.clip("c1").unwrap()), Vec::new());
    }

    #[test]
    fn everything_on_a_shot_is_found_in_order() {
        let mut shot = picture("c1", "T2", 1.0, 2.0);
        shot["keys"] = json!([
            {"at": 0.0, "ease": [0.0, 0.0, 1.0, 1.0], "property": "offsetX", "value": 0.9},
            {"at": 1.0, "ease": [0.0, 0.0, 1.0, 1.0], "property": "offsetX", "value": -0.3}
        ]);
        shot["videoEffects"] = json!([
            {"enabled": true, "id": "concat.edges", "params": {"mix": 100.0},
             "keys": {"mix": [{"at": 0.0, "value": 100.0, "ease": [0.0, 0.0, 1.0, 1.0]}]}},
            {"enabled": false, "id": "concat.halftone", "params": {}}
        ]);
        shot["follow"] =
            json!({"at": 100.5, "x": 0.4, "y": 0.3, "size": 0.2, "smoothness": 0.1, "zoom": 1.0});
        shot["speed"] = json!(0.8);
        let clips = vec![
            picture("c0", "T2", 0.0, 1.0),
            shot,
            // A transition over the cut into it, a layer over all of it, and
            // one on a lane beneath it, which reaches nothing of it.
            placed("t1", "transition", "T3", 0.8, 0.4, "concat.whip-pan"),
            placed("l1", "layer", "T4", 0.0, 5.0, "concat.vhs-tape"),
            placed("l0", "layer", "T1", 0.0, 5.0, "concat.warm"),
        ];
        let editor = editor(clips);
        let timeline = editor.project().active();
        let found = touches(timeline, timeline.clip("c1").unwrap());
        assert_eq!(
            found,
            vec![
                Touch::Keys {
                    property: KeyProperty::OffsetX,
                    count: 2,
                    first: 0.9,
                    last: -0.3
                },
                Touch::Follow { zoom: 1.0 },
                Touch::Speed {
                    speed: 0.8,
                    curve: false
                },
                Touch::Effect {
                    index: 0,
                    id: "concat.edges".to_owned(),
                    on: true,
                    keyed: true
                },
                Touch::Effect {
                    index: 1,
                    id: "concat.halftone".to_owned(),
                    on: false,
                    keyed: false
                },
                Touch::TransitionClip {
                    clip: "t1".to_owned(),
                    id: "concat.whip-pan".to_owned(),
                    at: Edge::Start
                },
                Touch::Layer {
                    clip: "l1".to_owned(),
                    ids: vec!["concat.vhs-tape".to_owned()]
                },
            ]
        );
    }

    #[test]
    fn a_transition_over_the_cut_out_of_it_is_at_its_end() {
        let clips = vec![
            picture("c1", "T2", 0.0, 2.0),
            placed("t1", "transition", "T3", 1.8, 0.4, "concat.glitch-warp"),
        ];
        let editor = editor(clips);
        let timeline = editor.project().active();
        let found = touches(timeline, timeline.clip("c1").unwrap());
        assert!(matches!(
            found.as_slice(),
            [Touch::TransitionClip { at: Edge::End, .. }]
        ));
    }

    #[test]
    fn a_layer_has_its_strength_and_its_ramps() {
        let mut layer = placed("l1", "layer", "T3", 0.0, 4.0, "concat.vhs-tape");
        layer["opacity"] = json!(0.6);
        layer["fadeIn"] = json!(0.5);
        let editor = editor(vec![picture("c1", "T2", 0.0, 4.0), layer]);
        let timeline = editor.project().active();
        let found = touches(timeline, timeline.clip("l1").unwrap());
        assert_eq!(
            found,
            vec![
                Touch::Opacity(0.6),
                Touch::Effect {
                    index: 0,
                    id: "concat.vhs-tape".to_owned(),
                    on: true,
                    keyed: false
                },
                Touch::Fades {
                    fade_in: 0.5,
                    fade_out: 0.0
                },
            ]
        );
    }
}
