// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A Freisteller kept on its shot.
//!
//! A Freisteller (a reveal) is laid as two copies of a shot's footage just
//! before it, on lanes above: the person cut out and ridden out of white
//! (the figure, its exposure keyed) and a one-frame white silhouette (its
//! curves lifted to white). Nothing links them to the shot but where they
//! sit: of the same footage - through any smooth or enhanced copy - the
//! figure ending where the shot starts, the white frame starting with the
//! figure. They only work drawn where the shot draws the person as it
//! starts, so when an edit moves the shot's picture - its scale, place or
//! turn at its first frame, its stretch, crop or flips, or the head it
//! follows - [`hand_on`] gives theirs the same, in the same step.
//!
//! They stay free: an edit of a Freisteller alone is left as it is, one
//! edited in the same step as its shot keeps what that step gave it, and a
//! property one keys is its own ride.

use std::collections::HashMap;
use std::sync::Arc;

use crate::model::{Clip, ClipKind, Crop, Follow, KeyProperty, Project, Timeline};

/// The effect that turns a cutout white: its curves lifted to the top.
pub const ADJUST: &str = "concat.adjust";
/// The effect a figure rides out of white on.
pub const EXPOSURE: &str = "concat.exposure";

/// Which of a Freisteller's two clips a clip is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// The person, ridden out of white.
    Figure,
    /// The one white frame of their silhouette.
    White,
}

/// Which part of a Freisteller `clip` is, if any: a cut-out picture made
/// white, or ridden out of white on its exposure.
pub fn part_of(clip: &Clip) -> Option<Part> {
    if clip.kind != ClipKind::Video || clip.cutout.is_none() {
        return None;
    }
    let white = clip.video_effects.iter().any(|link| {
        link.id == ADJUST
            && ["red", "green", "blue"].iter().all(|channel| {
                link.params.get(&format!("{channel}.0.y")) == Some(&1.0)
                    && link.params.get(&format!("{channel}.1.y")) == Some(&1.0)
            })
    });
    if white {
        return Some(Part::White);
    }
    clip.video_effects
        .iter()
        .any(|link| link.id == EXPOSURE && link.is_keyed("stops"))
        .then_some(Part::Figure)
}

/// The footage a clip shows, and the moment of it at `at` seconds of the
/// clip's own media: through the smooth copy it shows, and the enhanced
/// copy that one may be of, to the file they were made from.
pub fn footage(clip: &Clip, at: f64) -> (&str, f64) {
    let (mut media, mut at) = (clip.media_id.as_str(), at);
    // A copy of a copy at most: smooth slow motion of an enhanced clip.
    for _ in 0..2 {
        if let Some(link) = clip
            .smooth
            .as_ref()
            .filter(|link| link.on && link.copy == media && !link.original.is_empty())
        {
            media = &link.original;
            at += link.offset;
        } else if let Some(link) = clip
            .enhanced
            .as_ref()
            .filter(|link| link.on && link.copy == media && !link.original.is_empty())
        {
            media = &link.original;
            at += link.offset;
        } else {
            break;
        }
    }
    (media, at)
}

/// A moment of the footage a clip shows, as seconds of its own media.
fn own_seconds(clip: &Clip, moment: f64) -> f64 {
    moment - footage(clip, 0.0).1
}

/// A shot's Freisteller on `timeline`: the figures that end where it starts,
/// within half a frame, of the same footage, then the white frames that
/// start with them. Empty for a clip that is not a picture, or is a
/// Freisteller itself.
pub fn parts_of<'a>(timeline: &'a Timeline, shot: &Clip) -> Vec<&'a Clip> {
    if shot.kind != ClipKind::Video || part_of(shot).is_some() {
        return Vec::new();
    }
    let half = 0.5 / timeline.video.rate().max(1.0);
    let source = footage(shot, 0.0).0;
    let of_shot =
        |clip: &Clip, part: Part| part_of(clip) == Some(part) && footage(clip, 0.0).0 == source;
    let mut parts: Vec<&Clip> = timeline
        .clips
        .iter()
        .map(|clip| clip.as_ref())
        .filter(|clip| {
            of_shot(clip, Part::Figure) && (shot.start - (clip.start + clip.duration)).abs() < half
        })
        .collect();
    let figures = parts.len();
    for clip in timeline.clips.iter().map(|clip| clip.as_ref()) {
        if of_shot(clip, Part::White)
            && parts[..figures]
                .iter()
                .any(|figure| (figure.start - clip.start).abs() < half)
        {
            parts.push(clip);
        }
    }
    parts
}

/// What a shot hands its Freisteller: its picture as it starts.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Framing {
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    rotation: f64,
    stretch_x: f64,
    stretch_y: f64,
    crop: Option<Crop>,
    flip_h: bool,
    flip_v: bool,
    follow: Option<Follow>,
}

impl Framing {
    fn of(clip: &Clip) -> Self {
        Self {
            scale: first_value(clip, KeyProperty::Scale, clip.scale),
            offset_x: first_value(clip, KeyProperty::OffsetX, clip.offset_x),
            offset_y: first_value(clip, KeyProperty::OffsetY, clip.offset_y),
            rotation: first_value(clip, KeyProperty::Rotation, clip.rotation),
            stretch_x: clip.stretch_x,
            stretch_y: clip.stretch_y,
            crop: clip.crop,
            flip_h: clip.flip_h,
            flip_v: clip.flip_v,
            follow: clip.follow,
        }
    }

    /// Given to `part`: the same, but for a property it keys, which is its
    /// own ride, and the follow's pick moved into its own media's seconds.
    /// A pick its media does not reach - a copy of a shorter span - cannot
    /// be followed there, and its own follow stays.
    fn give(&self, shot: &Clip, part: &Clip, project: &Project) -> Clip {
        let mut given = part.clone();
        let mut set = |property: KeyProperty, value: f64| {
            if !part.is_keyed(property) {
                match property {
                    KeyProperty::Scale => given.scale = value,
                    KeyProperty::OffsetX => given.offset_x = value,
                    KeyProperty::OffsetY => given.offset_y = value,
                    _ => given.rotation = value,
                }
            }
        };
        set(KeyProperty::Scale, self.scale);
        set(KeyProperty::OffsetX, self.offset_x);
        set(KeyProperty::OffsetY, self.offset_y);
        set(KeyProperty::Rotation, self.rotation);
        given.stretch_x = self.stretch_x;
        given.stretch_y = self.stretch_y;
        given.crop = self.crop;
        given.flip_h = self.flip_h;
        given.flip_v = self.flip_v;
        given.follow = match self.follow {
            None => None,
            Some(follow) => {
                let at = own_seconds(part, footage(shot, follow.at).1);
                let reach = project
                    .media_by_id(&part.media_id)
                    .and_then(|media| media.duration);
                if at < -1e-6 || reach.is_some_and(|reach| at > reach + 1e-6) {
                    part.follow
                } else {
                    Some(Follow {
                        at: at.max(0.0),
                        ..follow
                    })
                }
            }
        };
        given
    }
}

/// A property's value at a clip's first frame: its first key when keyed,
/// else its constant.
fn first_value(clip: &Clip, property: KeyProperty, constant: f64) -> f64 {
    clip.keys
        .iter()
        .filter(|key| key.property == property)
        .min_by(|a, b| a.at.total_cmp(&b.at))
        .map_or(constant, |key| key.value)
}

/// After an edit that turned `before` into `after`: each shot whose picture
/// it moved hands the new framing to its Freisteller - see the module
/// notes. Only timelines and clips the edit wrote are looked at. Whether
/// any Freisteller moved.
pub fn hand_on(before: &Project, after: &mut Project) -> bool {
    let previous: HashMap<&str, &Arc<Timeline>> = before
        .timelines
        .iter()
        .map(|timeline| (timeline.id.as_str(), timeline))
        .collect();
    let mut moved = false;
    for index in 0..after.timelines.len() {
        let Some(old) = previous.get(after.timelines[index].id.as_str()).copied() else {
            continue;
        };
        if Arc::ptr_eq(old, &after.timelines[index]) {
            continue;
        }
        let given = given_on(old, &after.timelines[index], after);
        if given.is_empty() {
            continue;
        }
        let timeline = Arc::make_mut(&mut after.timelines[index]);
        for clip in given {
            if let Some(slot) = timeline.clips.iter_mut().find(|slot| slot.id == clip.id) {
                *slot = Arc::new(clip);
                moved = true;
            }
        }
    }
    moved
}

/// The Freisteller on `new` that take a framing from their shot, as they
/// become.
fn given_on(old: &Timeline, new: &Timeline, project: &Project) -> Vec<Clip> {
    let was: HashMap<&str, &Arc<Clip>> = old
        .clips
        .iter()
        .map(|clip| (clip.id.as_str(), clip))
        .collect();
    let mut given = Vec::new();
    for shot in &new.clips {
        let Some(before) = was.get(shot.id.as_str()) else {
            continue;
        };
        if Arc::ptr_eq(before, shot) || shot.kind != ClipKind::Video || part_of(shot).is_some() {
            continue;
        }
        let framing = Framing::of(shot);
        if Framing::of(before) == framing {
            continue;
        }
        for part in parts_of(new, shot) {
            // Edited in the same step, or made by it: what it was given
            // stands.
            let edited = was
                .get(part.id.as_str())
                .is_none_or(|old| Framing::of(old) != Framing::of(part));
            if edited {
                continue;
            }
            let clip = framing.give(shot, part, project);
            if clip != *part {
                given.push(clip);
            }
        }
    }
    given
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::commands::{ClipPatch, Command};
    use crate::editor::Editor;
    use crate::model::{Clip, Follow};

    const FRAME: f64 = 1.0 / 24.0;

    fn media(id: &str, path: &str, duration: f64) -> Value {
        json!({
            "id": id, "kind": "video", "name": path, "path": path,
            "duration": duration, "width": 1480, "height": 1080,
            "frameRate": 24.0, "frameRateFraction": "24/1",
            "hasAudio": false, "videoCodec": "h264"
        })
    }

    fn picture(
        id: &str,
        track: &str,
        media: &str,
        start: f64,
        duration: f64,
        source: f64,
    ) -> Value {
        json!({
            "id": id, "kind": "video", "mediaId": media, "name": id, "trackId": track,
            "start": start, "duration": duration, "sourceStart": source, "speed": 1.0,
            "scale": 3.0, "offsetX": 0.1, "offsetY": 0.0, "rotation": 0.0,
            "opacity": 1.0, "volume": 0.0, "fadeIn": 0.0, "fadeOut": 0.0,
            "preservePitch": true, "filters": [], "videoEffects": [], "keys": []
        })
    }

    fn cut_out(mut clip: Value) -> Value {
        clip["cutout"] = json!({"mode": "auto", "subject": "person", "feather": 0.005});
        clip
    }

    /// The figure: four frames before the shot at 1 s, of the frames before
    /// its own, ridden out of white.
    fn figure(id: &str, media: &str, source_end: f64) -> Value {
        let mut clip = cut_out(picture(
            id,
            "T4",
            media,
            1.0 - 4.0 * FRAME,
            4.0 * FRAME,
            source_end - 4.0 * FRAME,
        ));
        clip["videoEffects"] = json!([{
            "enabled": true, "id": "concat.exposure", "params": {"stops": 0.0},
            "keys": {"stops": [
                {"at": 0.25, "value": 3.5, "ease": [0.42, 0.0, 0.58, 1.0]},
                {"at": 1.0, "value": 0.0, "ease": [0.42, 0.0, 0.58, 1.0]}
            ]}
        }]);
        clip
    }

    fn white(id: &str, media: &str, source: f64) -> Value {
        let mut clip = cut_out(picture(id, "T5", media, 1.0 - 4.0 * FRAME, FRAME, source));
        let mut params = serde_json::Map::new();
        for channel in ["red", "green", "blue"] {
            for (point, x) in [(0, 0.0), (1, 1.0)] {
                params.insert(format!("{channel}.{point}.x"), json!(x));
                params.insert(format!("{channel}.{point}.y"), json!(1.0));
            }
        }
        clip["videoEffects"] = json!([{"enabled": true, "id": "concat.adjust", "params": params}]);
        clip
    }

    fn editor(clips: Vec<Value>) -> Editor {
        let tracks: Vec<Value> = (1..=5)
            .map(|n| json!({"id": format!("T{n}"), "muted": false, "visible": true}))
            .collect();
        let video = json!({"width": 1080, "height": 2400, "rateNum": 24, "rateDen": 1});
        let document = json!({
            "version": 2, "concat": "0.1.0", "name": "Freisteller", "fonts": [],
            "media": [
                media("m1", "/film.mkv", 6000.0),
                media("m2", "/tween-figure.mp4", 2.2),
                media("m3", "/tween-shot.mp4", 2.6),
                media("m9", "/other.mkv", 600.0),
            ],
            "video": video, "tracks": tracks, "clips": clips,
            "activeTimelineId": "TL1",
            "timelines": [{"id": "TL1", "name": "Timeline 1", "tracks": tracks, "video": video, "clips": clips}],
        });
        Editor::from_document(&document).expect("the document opens")
    }

    /// A shot at 1 s of the film's second 100, its figure and white frame.
    fn reveal() -> Editor {
        editor(vec![
            picture("c1", "T2", "m1", 1.0, 1.0, 100.0),
            figure("c2", "m1", 100.0),
            white("c3", "m1", 100.0 - 4.0 * FRAME),
        ])
    }

    fn clip(editor: &Editor, id: &str) -> Clip {
        editor.project().active().clip(id).expect("exists").clone()
    }

    fn place(editor: &mut Editor, id: &str, offset_x: f64) {
        editor
            .apply(Command::SetClipTransform {
                clip_id: id.to_owned(),
                scale: None,
                offset_x: Some(offset_x),
                offset_y: None,
                rotation: None,
                stretch_x: None,
                stretch_y: None,
            })
            .expect("places");
    }

    fn follow(at: f64) -> Follow {
        Follow {
            at,
            x: 0.45,
            y: 0.22,
            size: 0.3,
            smoothness: 0.1,
            zoom: 1.1,
            centre: false,
        }
    }

    #[test]
    fn the_parts_of_a_shot_are_found_by_where_they_sit() {
        let mut clips = vec![
            picture("c1", "T2", "m1", 1.0, 1.0, 100.0),
            figure("c2", "m1", 100.0),
            white("c3", "m1", 100.0 - 4.0 * FRAME),
            // Laid the same way, but of other footage: not this shot's.
            figure("c4", "m9", 50.0),
        ];
        clips[3]["trackId"] = json!("T3");
        // The shot before it, ending where the figures do.
        clips.push(picture("c5", "T2", "m1", 0.0, 1.0, 10.0));
        let editor = editor(clips);
        let timeline = editor.project().active();
        let shot = timeline.clip("c1").unwrap();
        let ids: Vec<&str> = super::parts_of(timeline, shot)
            .iter()
            .map(|clip| clip.id.as_str())
            .collect();
        assert_eq!(ids, ["c2", "c3"]);
        assert!(
            super::parts_of(timeline, timeline.clip("c2").unwrap()).is_empty(),
            "a part has none"
        );
        assert!(super::parts_of(timeline, timeline.clip("c5").unwrap()).is_empty());
    }

    #[test]
    fn moving_a_shot_moves_its_freisteller_in_one_step() {
        let mut editor = reveal();
        place(&mut editor, "c1", 0.4);
        assert_eq!(clip(&editor, "c2").offset_x, 0.4);
        assert_eq!(clip(&editor, "c3").offset_x, 0.4);
        assert!(editor.undo());
        assert_eq!(clip(&editor, "c1").offset_x, 0.1);
        assert_eq!(
            clip(&editor, "c2").offset_x,
            0.1,
            "one undo takes both back"
        );
        assert_eq!(clip(&editor, "c3").offset_x, 0.1);
    }

    #[test]
    fn a_keyed_shot_hands_on_its_first_frame() {
        let mut shot = picture("c1", "T2", "m1", 1.0, 1.0, 100.0);
        shot["keys"] = json!([
            {"at": 0.0, "ease": [0.0, 0.0, 0.58, 1.0], "property": "scale", "value": 3.5},
            {"at": 0.3, "ease": [0.0, 0.0, 0.58, 1.0], "property": "scale", "value": 3.0}
        ]);
        let mut editor = editor(vec![
            shot,
            figure("c2", "m1", 100.0),
            white("c3", "m1", 100.0 - 4.0 * FRAME),
        ]);
        place(&mut editor, "c1", -0.2);
        let figure = clip(&editor, "c2");
        assert_eq!((figure.scale, figure.offset_x), (3.5, -0.2));
        assert!(figure.keys.is_empty(), "handed as its constants");
    }

    #[test]
    fn the_follow_is_handed_on_in_each_copys_seconds() {
        // The shot shows a smooth copy that starts a second before it; the
        // figure its own copy of the frames before; the white frame the
        // film itself.
        let mut shot = picture("c1", "T2", "m3", 1.0, 1.0, 1.0);
        shot["smooth"] = json!({"original": "m1", "copy": "m3", "on": true, "offset": 99.0, "factor": 2, "method": "ai"});
        let mut figure = figure("c2", "m2", 1.0 + 4.0 * FRAME);
        figure["smooth"] = json!({"original": "m1", "copy": "m2", "on": true, "offset": 99.0 - 4.0 * FRAME, "factor": 2, "method": "ai"});
        let mut editor = editor(vec![shot, figure, white("c3", "m1", 100.0 - 4.0 * FRAME)]);
        editor
            .apply(Command::SetClipFollow {
                clip_id: "c1".to_owned(),
                follow: Some(follow(1.5)),
            })
            .expect("follows");
        let at = |id: &str| clip(&editor, id).follow.expect("follows").at;
        assert!(
            (at("c2") - (1.5 + 4.0 * FRAME)).abs() < 1e-9,
            "{}",
            at("c2")
        );
        assert!((at("c3") - 100.5).abs() < 1e-9, "{}", at("c3"));
        assert_eq!(clip(&editor, "c2").follow.unwrap().zoom, 1.1);
        // Off again, off for them too.
        editor
            .apply(Command::SetClipFollow {
                clip_id: "c1".to_owned(),
                follow: None,
            })
            .expect("stops");
        assert_eq!(clip(&editor, "c2").follow, None);
        assert_eq!(clip(&editor, "c3").follow, None);
    }

    #[test]
    fn a_pick_a_copy_does_not_reach_is_not_handed_on() {
        let mut shot = picture("c1", "T2", "m3", 1.0, 1.0, 1.0);
        shot["smooth"] = json!({"original": "m1", "copy": "m3", "on": true, "offset": 99.0, "factor": 2, "method": "ai"});
        let mut figure = figure("c2", "m2", 1.0 + 4.0 * FRAME);
        figure["smooth"] = json!({"original": "m1", "copy": "m2", "on": true, "offset": 99.0 - 4.0 * FRAME, "factor": 2, "method": "ai"});
        let mut editor = editor(vec![shot, figure]);
        // 2.5 s into the shot's copy is 2.67 s into the figure's 2.2.
        editor
            .apply(Command::SetClipFollow {
                clip_id: "c1".to_owned(),
                follow: Some(follow(2.5)),
            })
            .expect("follows");
        assert_eq!(clip(&editor, "c2").follow, None);
    }

    #[test]
    fn an_edit_that_leaves_the_picture_alone_leaves_them_alone() {
        let mut editor = reveal();
        // Placed apart on purpose.
        place(&mut editor, "c2", 0.25);
        editor
            .apply(Command::UpdateClip {
                clip_id: "c1".to_owned(),
                patch: ClipPatch {
                    volume: Some(0.5),
                    ..Default::default()
                },
            })
            .expect("updates");
        assert_eq!(clip(&editor, "c2").offset_x, 0.25);
        assert_eq!(clip(&editor, "c3").offset_x, 0.1, "the shot did not move");
    }

    #[test]
    fn a_freisteller_edited_with_its_shot_keeps_what_it_was_given() {
        let mut editor = reveal();
        let transform = |id: &str, offset_x: f64| Command::SetClipTransform {
            clip_id: id.to_owned(),
            scale: None,
            offset_x: Some(offset_x),
            offset_y: None,
            rotation: None,
            stretch_x: None,
            stretch_y: None,
        };
        editor
            .apply(Command::Batch {
                commands: vec![transform("c1", 0.4), transform("c2", 0.6)],
            })
            .expect("places");
        assert_eq!(clip(&editor, "c2").offset_x, 0.6);
        assert_eq!(clip(&editor, "c3").offset_x, 0.4);
    }

    #[test]
    fn a_property_a_freisteller_keys_is_its_own() {
        let mut figure = figure("c2", "m1", 100.0);
        figure["keys"] = json!([
            {"at": 0.0, "ease": [0.0, 0.0, 1.0, 1.0], "property": "offsetX", "value": -0.3},
            {"at": 1.0, "ease": [0.0, 0.0, 1.0, 1.0], "property": "offsetX", "value": 0.3}
        ]);
        let mut editor = editor(vec![picture("c1", "T2", "m1", 1.0, 1.0, 100.0), figure]);
        editor
            .apply(Command::SetClipTransform {
                clip_id: "c1".to_owned(),
                scale: Some(3.4),
                offset_x: Some(0.4),
                offset_y: None,
                rotation: None,
                stretch_x: None,
                stretch_y: None,
            })
            .expect("places");
        let figure = clip(&editor, "c2");
        assert_eq!(figure.scale, 3.4);
        assert_eq!(figure.offset_x, 0.1, "keyed: left to its ride");
        assert_eq!(figure.keys.len(), 2);
    }

    #[test]
    fn a_follow_pick_moves_with_the_smooth_copy() {
        let mut shot = picture("c1", "T2", "m1", 1.0, 1.0, 100.0);
        shot["smooth"] = json!({"original": "m1", "copy": "m3", "on": false, "offset": 99.0, "factor": 2, "method": "ai"});
        shot["follow"] = serde_json::to_value(follow(100.5)).unwrap();
        let mut editor = editor(vec![shot]);
        let smooth = |editor: &mut Editor, on: bool| {
            editor
                .apply(Command::SetClipSmooth {
                    clip_id: "c1".to_owned(),
                    on,
                })
                .expect("switches");
        };
        smooth(&mut editor, true);
        let shot = clip(&editor, "c1");
        assert_eq!((shot.media_id.as_str(), shot.source_start), ("m3", 1.0));
        assert!((shot.follow.unwrap().at - 1.5).abs() < 1e-9);
        smooth(&mut editor, false);
        assert!((clip(&editor, "c1").follow.unwrap().at - 100.5).abs() < 1e-9);
    }
}
