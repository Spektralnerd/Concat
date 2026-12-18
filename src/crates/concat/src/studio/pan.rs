// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Spektralnerd (fork of jub0t/Concat)

//! Fork: a pan set by its two ends. The Transform keys a move one key at
//! a time, at the playhead, and a value typed between two keys lays a
//! third; this sets where a move starts and ends, and when, wherever the
//! playhead is. It writes the property's first and last key - keys like
//! any other, so the keys stay the way to do more.

use concat_project::model::{ClipKey, KEY_EPSILON, KeyEase, KeyProperty, ranges};

use super::*;

/// What a pan moves, in the order the panel lists them.
const PANNED: [KeyProperty; 3] = [
    KeyProperty::OffsetX,
    KeyProperty::OffsetY,
    KeyProperty::Scale,
];

/// The ways a move runs, in the order the panel offers them.
const EASES: [KeyEase; 4] = [KeyEase::LINEAR, KeyEase::IN_OUT, KeyEase::IN, KeyEase::OUT];

/// One end of a move: where in the clip (`0..=1`), its value, and how it
/// is approached from the key before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct End {
    at: f64,
    value: f64,
    ease: KeyEase,
}

/// What an edit of the panel changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    From(f64),
    To(f64),
    /// Where the move starts, `0..=1` of the clip.
    Start(f64),
    /// Where it is over.
    Finish(f64),
}

/// The two ends a property's keys make: its first and its last key. One
/// key is one end, held to the clip's other edge - the start if it sits in
/// the clip's first half - and no keys are the whole clip at the constant.
fn ends(keys: &[ClipKey], constant: f64) -> (End, End) {
    let end = |key: &ClipKey| End {
        at: key.at,
        value: key.value,
        ease: key.ease,
    };
    match keys {
        [] => (
            End {
                at: 0.0,
                value: constant,
                ease: KeyEase::LINEAR,
            },
            End {
                at: 1.0,
                value: constant,
                ease: KeyEase::LINEAR,
            },
        ),
        [only] if only.at > 0.5 => (
            End {
                at: 0.0,
                value: only.value,
                ease: KeyEase::LINEAR,
            },
            end(only),
        ),
        [only] => (
            end(only),
            End {
                at: 1.0,
                value: only.value,
                ease: KeyEase::LINEAR,
            },
        ),
        [first, .., last] => (end(first), end(last)),
    }
}

/// What an edit writes: the end keys it lifts first (by where they sit),
/// then the two ends to set. Keys between the ends stay, and a moved end
/// stops `gap` short of its neighbour - the other end, or the nearest key
/// between - so the keys keep their order.
fn plan(
    keys: &[ClipKey],
    constant: f64,
    scale: bool,
    part: Part,
    gap: f64,
) -> (Vec<f64>, [End; 2]) {
    let (mut start, mut end) = ends(keys, constant);
    let value = |v: f64| {
        if scale {
            v.clamp(ranges::MIN_SCALE, ranges::MAX_SCALE)
        } else {
            v
        }
    };
    // The nearest keys inside the ends, which an end may not pass.
    let after_start = if keys.len() > 2 { keys[1].at } else { end.at };
    let before_end = if keys.len() > 2 {
        keys[keys.len() - 2].at
    } else {
        start.at
    };
    match part {
        Part::From(v) if v.is_finite() => start.value = value(v),
        Part::To(v) if v.is_finite() => end.value = value(v),
        Part::Start(at) if at.is_finite() => start.at = at.clamp(0.0, (after_start - gap).max(0.0)),
        Part::Finish(at) if at.is_finite() => end.at = at.clamp((before_end + gap).min(1.0), 1.0),
        _ => {}
    }
    let placed: Vec<f64> = match keys {
        [] => Vec::new(),
        [only] => vec![only.at],
        [first, .., last] => vec![first.at, last.at],
    };
    let lift = placed
        .into_iter()
        .filter(|&at| (at - start.at).abs() > KEY_EPSILON && (at - end.at).abs() > KEY_EPSILON)
        .collect();
    (lift, [start, end])
}

/// The ease every key after the first shares, by its place in `EASES`;
/// -1 for a mix, or a curve of the person's own.
fn ease_of(keys: &[ClipKey]) -> i32 {
    let Some(first) = keys.get(1) else {
        return 0;
    };
    let shared = keys[1..].iter().all(|key| key.ease.is(first.ease));
    match EASES.iter().position(|ease| ease.is(first.ease)) {
        Some(index) if shared => index as i32,
        _ => -1,
    }
}

/// A fraction worn as a whole percent, the way the panel's fields read.
fn percent(value: f64) -> i64 {
    (value * 100.0).round() as i64
}

impl Studio {
    /// The clip a pan edits: the one picture selected, on a track that is
    /// not locked.
    fn pan_target(&self) -> Option<&Clip> {
        let id = self.sole_selection()?;
        let clip = self.clip(&id)?;
        (clip.kind.is_visual() && !self.locked(&clip.track_id)).then_some(clip)
    }

    /// The picture's size at scale one, in frame widths and heights: fitted
    /// inside the frame, through its crop, pulled by Width and Height.
    fn pan_picture(&self, clip: &Clip) -> Option<(f64, f64)> {
        let media = self.project().media_by_id(&clip.media_id)?;
        let (width, height) = (f64::from(media.width?), f64::from(media.height?));
        let crop = clip.crop.unwrap_or_default().tidy();
        let (cw, ch) = (
            width * (1.0 - crop.left - crop.right),
            height * (1.0 - crop.top - crop.bottom),
        );
        let (fw, fh) = self.output_size();
        let (fw, fh) = (f64::from(fw), f64::from(fh));
        if !(cw > 0.0 && ch > 0.0 && fw > 0.0 && fh > 0.0) {
            return None;
        }
        let fit = (fw / cw).min(fh / ch);
        Some((
            cw * fit / fw * clip.stretch_x,
            ch * fit / fh * clip.stretch_y,
        ))
    }

    /// The `Pan` global's rows - across, down, zoom - for the one picture
    /// selected; none otherwise. And a line for the section's header.
    pub(super) fn pan_rows(&self) -> (Vec<PanData>, String) {
        let Some(clip) = self.pan_target() else {
            return (Vec::new(), String::new());
        };
        let picture = self.pan_picture(clip);
        let mut summary = Vec::new();
        let rows: Vec<PanData> = PANNED
            .iter()
            .map(|&property| {
                let keys: Vec<ClipKey> = clip.keys_on(property).copied().collect();
                let (start, end) = ends(&keys, clip.constant(property));
                // Where the picture's edge comes into the frame, at each end's
                // own zoom: the shift along this axis, or the zoom that covers.
                let scale = |at: f64| clip.value_at(KeyProperty::Scale, at);
                let (hint, beyond) = match (property, picture) {
                    (KeyProperty::OffsetX | KeyProperty::OffsetY, Some((w, h))) => {
                        let size = if property == KeyProperty::OffsetX {
                            w
                        } else {
                            h
                        };
                        let edge = |at: f64| (scale(at) * size - 1.0) / 2.0;
                        let (a, b) = (edge(start.at), edge(end.at));
                        if a.min(b) <= 0.0 {
                            (t("pan.smaller"), false)
                        } else {
                            let beyond = start.value.abs() > a + 1e-4 || end.value.abs() > b + 1e-4;
                            let edge = percent(a.min(b));
                            (
                                tf(if beyond { "pan.beyond" } else { "pan.edge" }, &[&edge]),
                                beyond,
                            )
                        }
                    }
                    (KeyProperty::Scale, Some((w, h))) => {
                        let fill = (1.0 / w).max(1.0 / h);
                        let beyond = start.value < fill - 1e-4 || end.value < fill - 1e-4;
                        (
                            tf(
                                if beyond { "pan.under" } else { "pan.fill" },
                                &[&percent(fill)],
                            ),
                            beyond,
                        )
                    }
                    _ => (String::new(), false),
                };
                if !keys.is_empty() {
                    let name = match property {
                        KeyProperty::OffsetX => "X".to_owned(),
                        KeyProperty::OffsetY => "Y".to_owned(),
                        _ => t("pan.zoom"),
                    };
                    summary.push(format!(
                        "{name} {} → {} %",
                        percent(start.value),
                        percent(end.value)
                    ));
                }
                PanData {
                    keyed: !keys.is_empty(),
                    keys: keys.len() as i32,
                    from: start.value as f32,
                    to: end.value as f32,
                    start: (start.at * clip.duration) as f32,
                    end: (end.at * clip.duration) as f32,
                    length: clip.duration as f32,
                    ease: ease_of(&keys),
                    hint: hint.into(),
                    beyond,
                }
            })
            .collect();
        let summary = if summary.is_empty() {
            t("pan.still")
        } else {
            summary.join(" · ")
        };
        (rows, summary)
    }

    /// Sets one end of a move - its value, or when it starts or is over,
    /// in seconds into the clip - wherever the playhead is. A property not
    /// keyed yet gets its two keys here, the clip's whole length apart.
    pub fn pan_set(&mut self, what: i32, part: &str, value: f64) {
        let Some(&property) = usize::try_from(what).ok().and_then(|row| PANNED.get(row)) else {
            return;
        };
        let Some(clip) = self.pan_target() else {
            return;
        };
        if clip.duration <= 0.0 {
            return;
        }
        let part = match part {
            "from" => Part::From(value),
            "to" => Part::To(value),
            "start" => Part::Start(value / clip.duration),
            "end" => Part::Finish(value / clip.duration),
            _ => return,
        };
        let keys: Vec<ClipKey> = clip.keys_on(property).copied().collect();
        // A move lasts a frame at the least.
        let video = self.project().active().video;
        let frame = video.rate_den.max(1) as f64 / video.rate_num.max(1) as f64;
        let gap = (frame / clip.duration).max(KEY_EPSILON * 2.0);
        let (lift, set) = plan(
            &keys,
            clip.constant(property),
            property == KeyProperty::Scale,
            part,
            gap,
        );
        let clip_id = clip.id.clone();
        let mut commands: Vec<Command> = lift
            .into_iter()
            .map(|at| Command::ClearClipKey {
                clip_id: clip_id.clone(),
                property,
                at,
            })
            .collect();
        commands.extend(set.into_iter().map(|end| Command::SetClipKey {
            clip_id: clip_id.clone(),
            property,
            at: end.at,
            value: end.value,
            ease: end.ease,
        }));
        // A drag on a field is one step to undo, not one per frame of it.
        self.apply_knob(format!("pan:{what}:{clip_id}"), Command::Batch { commands });
    }

    /// How the move runs: every key after the first eased alike.
    pub fn pan_ease(&mut self, what: i32, ease: i32) {
        let (Some(&property), Some(&ease)) = (
            usize::try_from(what).ok().and_then(|row| PANNED.get(row)),
            usize::try_from(ease)
                .ok()
                .and_then(|index| EASES.get(index)),
        ) else {
            return;
        };
        let Some(clip) = self.pan_target() else {
            return;
        };
        let clip_id = clip.id.clone();
        let commands: Vec<Command> = clip
            .keys_on(property)
            .skip(1)
            .map(|key| Command::SetClipKey {
                clip_id: clip_id.clone(),
                property,
                at: key.at,
                value: key.value,
                ease,
            })
            .collect();
        if !commands.is_empty() {
            self.apply(Command::Batch { commands });
        }
    }

    /// Only the two ends left: the keys between them, which stop the move
    /// on its way, taken off.
    pub fn pan_trim(&mut self, what: i32) {
        let Some(&property) = usize::try_from(what).ok().and_then(|row| PANNED.get(row)) else {
            return;
        };
        let Some(clip) = self.pan_target() else {
            return;
        };
        let keys: Vec<f64> = clip.keys_on(property).map(|key| key.at).collect();
        if keys.len() < 3 {
            return;
        }
        let clip_id = clip.id.clone();
        let commands = keys[1..keys.len() - 1]
            .iter()
            .map(|&at| Command::ClearClipKey {
                clip_id: clip_id.clone(),
                property,
                at,
            })
            .collect();
        self.apply(Command::Batch { commands });
    }

    /// No move: every key of the property off, its constant left.
    pub fn pan_remove(&mut self, what: i32) {
        let Some(&property) = usize::try_from(what).ok().and_then(|row| PANNED.get(row)) else {
            return;
        };
        let Some(clip) = self.pan_target() else {
            return;
        };
        if !clip.is_keyed(property) {
            return;
        }
        let clip_id = clip.id.clone();
        self.apply(Command::ClearClipKeys { clip_id, property });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(at: f64, value: f64) -> ClipKey {
        ClipKey {
            property: KeyProperty::OffsetX,
            at,
            value,
            ease: KeyEase::IN_OUT,
        }
    }

    #[test]
    fn no_keys_become_a_move_over_the_whole_clip() {
        let (lift, [a, b]) = plan(&[], 0.25, false, Part::To(-0.5), 0.01);
        assert!(lift.is_empty());
        assert_eq!((a.at, a.value, b.at, b.value), (0.0, 0.25, 1.0, -0.5));
        let (_, [a, b]) = plan(&[], 0.25, false, Part::From(0.6), 0.01);
        assert_eq!((a.value, b.value), (0.6, 0.25));
    }

    #[test]
    fn the_ends_are_the_first_and_last_key_wherever_the_playhead_is() {
        let keys = [
            key(0.0, 0.66),
            key(0.4, 0.1),
            key(0.7, -0.2),
            key(1.0, -0.74),
        ];
        let (lift, [a, b]) = plan(&keys, 0.0, false, Part::To(-0.9), 0.01);
        assert!(lift.is_empty(), "the ends stay where they sit: {lift:?}");
        assert_eq!((a.at, a.value), (0.0, 0.66));
        assert_eq!((b.at, b.value, b.ease), (1.0, -0.9, KeyEase::IN_OUT));
    }

    #[test]
    fn an_end_moves_in_time_and_stops_short_of_its_neighbour() {
        let keys = [key(0.0, 0.66), key(1.0, -0.74)];
        let (lift, [a, b]) = plan(&keys, 0.0, false, Part::Finish(0.5), 0.01);
        assert_eq!(lift, vec![1.0]);
        assert_eq!((a.at, b.at, b.value), (0.0, 0.5, -0.74));
        // Not past the start, nor past a key between.
        let (_, [_, b]) = plan(&keys, 0.0, false, Part::Finish(-1.0), 0.01);
        assert!((b.at - 0.01).abs() < 1e-9);
        let keys = [key(0.0, 0.66), key(0.6, 0.0), key(1.0, -0.74)];
        let (_, [a, _]) = plan(&keys, 0.0, false, Part::Start(0.9), 0.01);
        assert!((a.at - 0.59).abs() < 1e-9);
    }

    #[test]
    fn one_key_is_the_end_on_its_own_half() {
        let (lift, [a, b]) = plan(&[key(0.8, 0.3)], 0.0, false, Part::From(-0.3), 0.01);
        assert!(lift.is_empty());
        assert_eq!((a.at, a.value, b.at, b.value), (0.0, -0.3, 0.8, 0.3));
        let (lift, [a, b]) = plan(&[key(0.1, 0.3)], 0.0, false, Part::Start(0.0), 0.01);
        assert_eq!(lift, vec![0.1]);
        assert_eq!((a.at, b.at, b.value), (0.0, 1.0, 0.3));
    }

    #[test]
    fn a_zoom_stays_in_the_model_range_and_an_offset_is_free() {
        let (_, [_, b]) = plan(&[], 1.0, true, Part::To(20.0), 0.01);
        assert_eq!(b.value, ranges::MAX_SCALE);
        let (_, [_, b]) = plan(&[], 0.0, false, Part::To(-4.5), 0.01);
        assert_eq!(b.value, -4.5);
    }

    #[test]
    fn the_ease_is_named_when_every_key_after_the_first_shares_it() {
        assert_eq!(ease_of(&[key(0.0, 0.0), key(1.0, 1.0)]), 1);
        let mut mixed = [key(0.0, 0.0), key(0.5, 0.5), key(1.0, 1.0)];
        mixed[2].ease = KeyEase::LINEAR;
        assert_eq!(ease_of(&mixed), -1);
        assert_eq!(ease_of(&[]), 0);
    }
}
