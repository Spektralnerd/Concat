// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Fork: a beat edit's looks as one tap each.
//!
//! *Freisteller* - a cut's people shown first: before the cut, the next
//! shot's people appear over the shot still playing, cut out of their
//! picture, one frame pure white, then over-exposed and coming down to
//! their own light at the cut, where their background follows. Two clips
//! of the next shot, in step with it, on lanes above: the people with an
//! Exposure riding down, and over them, for one frame, the same people
//! turned white by the Adjust curves. Both cut out by the person model,
//! which the window runs for their few frames like any other cutout.
//!
//! *Beat effects* - flashes, exposure pulses, strobes, zoom punches and
//! shakes put on the beats of the song's grid within the selected clips:
//! every beat, every first beat of a bar, every other beat, or every half
//! beat. Each is plain Concat underneath - shapes, keys and packages the
//! person can change afterwards like any other.

use std::collections::BTreeMap;

use concat_project::beats::{CutMarks, beat_cuts, beat_cuts_by_level, timeline_of};
use concat_project::model::{
    Cutout, CutoutMode, KeyEase, KeyProperty, ParamKey, ShapeKind, ShapeStyle, Subject,
};

use super::*;

/// The package that brings the revealed people down from over-exposed.
const EXPOSURE: &str = "concat.exposure";
/// The package that turns them white: every channel's curve flat at white.
const ADJUST: &str = "concat.adjust";
const SHAKE: &str = "concat.beat-shake";
/// Fork: the one-hit punch a template's zoom punches are made of.
const IMPACT: &str = "concat.impact";
/// How long a template's punch layer runs.
const PUNCH_SECONDS: f64 = 0.5;
/// How soft a revealed person's edge is: crisp, as the look has it.
const REVEAL_FEATHER: f64 = 0.005;

/// One beat of the song on the timeline.
#[derive(Clone, Copy, Debug)]
pub(super) struct SongBeat {
    /// Timeline seconds.
    pub at: f64,
    /// The first beat of a bar.
    pub bar: bool,
    /// Its place in the song's count, for every other beat.
    pub index: i64,
    /// Fork: how loud the song's part around it is: 0 quiet, 1 in between,
    /// 2 loud; 1 where the grid knows no loudness.
    pub level: u8,
}

/// Fork: which of the song's parts an effect lands in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    All,
    Quiet,
    Mid,
    Loud,
}

impl Part {
    pub fn parse(name: &str) -> Part {
        match name {
            "quiet" => Part::Quiet,
            "mid" => Part::Mid,
            "loud" => Part::Loud,
            _ => Part::All,
        }
    }

    fn takes(self, level: u8) -> bool {
        match self {
            Part::All => true,
            Part::Quiet => level == 0,
            Part::Mid => level == 1,
            Part::Loud => level >= 2,
        }
    }
}

/// Which beats an effect lands on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Every {
    Beat,
    Bar,
    Other,
    Half,
}

impl Every {
    pub fn parse(name: &str) -> Every {
        match name {
            "bar" => Every::Bar,
            "other" => Every::Other,
            "half" => Every::Half,
            _ => Every::Beat,
        }
    }
}

/// The parameters that make the Adjust package draw white.
fn white_params() -> BTreeMap<String, f64> {
    let mut params = BTreeMap::new();
    for channel in ["red", "green", "blue"] {
        for (point, x) in [(0, 0.0), (1, 1.0)] {
            params.insert(format!("{channel}.{point}.x"), x);
            params.insert(format!("{channel}.{point}.y"), 1.0);
        }
    }
    params
}

fn param_keys(keys: &[(f64, f64)], ease: KeyEase) -> Vec<ParamKey> {
    keys.iter()
        .map(|&(at, value)| ParamKey {
            at: at.clamp(0.0, 1.0),
            value,
            ease,
        })
        .collect()
}

/// An Exposure link riding the keys given, `(at, stops)`.
fn exposure_link(keys: &[(f64, f64)], ease: KeyEase) -> AppliedFilter {
    let mut link = AppliedFilter::new(EXPOSURE);
    link.params.insert("stops".into(), 0.0);
    link.keys.insert("stops".into(), param_keys(keys, ease));
    link
}

/// What part of a Freisteller a clip is, by what it is made of: the people
/// coming down from over-exposed, or their white frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RevealPart {
    Figure,
    White,
}

pub(super) fn reveal_part(clip: &Clip) -> Option<RevealPart> {
    if clip.kind != model::ClipKind::Video || clip.cutout.is_none() {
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
        return Some(RevealPart::White);
    }
    clip.video_effects
        .iter()
        .any(|link| link.id == EXPOSURE && link.is_keyed("stops"))
        .then_some(RevealPart::Figure)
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

/// A pattern of steps in beats as typed: "2", "2 2 1 1", "2-2-1-1",
/// "4·2·1·1", "1 0,5 0,5" - a comma between digits is a decimal mark
/// where it cannot be a list, as German writes halves.
pub(super) fn parse_pattern(text: &str) -> Vec<f64> {
    let mut steps = Vec::new();
    for token in text.split(|c: char| c.is_whitespace() || "-·;/|+x*".contains(c)) {
        if token.is_empty() {
            continue;
        }
        match token.replace(',', ".").parse::<f64>() {
            Ok(step) => steps.push(step),
            Err(_) => steps.extend(token.split(',').filter_map(|part| part.parse::<f64>().ok())),
        }
    }
    steps.retain(|step| step.is_finite() && *step >= 0.125 && *step <= 64.0);
    steps
}

impl Studio {
    /// Fork: the selected song's beat grid made cuts - a cut every so
    /// many beats in turn, as `pattern` says - for the Scenes sheet to lay
    /// scenes between: the beat edit, and one gap filled at a time from
    /// the playhead.
    pub fn beats_to_cuts(&mut self, pattern: &str) {
        let Some((media, from, to)) = self.song_span() else {
            return;
        };
        let Some(grid) = media.beats.as_ref() else {
            return;
        };
        let steps = parse_pattern(pattern);
        if steps.is_empty() {
            self.notify(&t("beatcut.badPattern"), true);
            return;
        }
        let times = beat_cuts(grid, &steps, from, to);
        self.lay_song_cuts(&media, times, &format!("{steps:?}"));
    }

    /// Fork: the grid as cuts by the song's own build: so many beats a cut
    /// in its quiet parts, so many in between, so many in its loud ones -
    /// `steps` as typed, "4 2 1", a missing one taking the last before it.
    pub fn beats_to_cuts_by_parts(&mut self, steps: &str) {
        let Some((media, from, to)) = self.song_span() else {
            return;
        };
        let Some(grid) = media.beats.as_ref() else {
            return;
        };
        if grid.loudness.is_empty() {
            self.notify(&t("beatcut.detectAgain"), true);
            return;
        }
        let typed = parse_pattern(steps);
        let Some(&last) = typed.last() else {
            self.notify(&t("beatcut.badPattern"), true);
            return;
        };
        let pick = |index: usize| typed.get(index).copied().unwrap_or(last);
        let levels = [pick(0), pick(1), pick(2)];
        let times = beat_cuts_by_level(grid, levels, from, to);
        self.lay_song_cuts(&media, times, &format!("parts {levels:?}"));
    }

    /// Fork: the selected song, with a grid, and the stretch of its file
    /// its clip plays; a word on screen when there is none.
    fn song_span(&mut self) -> Option<(model::MediaItem, f64, f64)> {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            self.notify(&t("beatcut.pickSong"), true);
            return None;
        };
        let Some(media) = self.sounding_media(&clip).cloned() else {
            self.notify(&t("beatcut.pickSong"), true);
            return None;
        };
        if media.beats.as_ref().is_none_or(|grid| grid.beats.len() < 2) {
            self.notify(&t("beatfx.noBeats"), true);
            return None;
        }
        let from = clip.source_start;
        let to = clip.source_start + concat_project::speed::source_consumed(&clip, clip.duration);
        Some((media, from, to))
    }

    /// Fork: `times` kept as the song's cuts, one undo step.
    fn lay_song_cuts(&mut self, media: &model::MediaItem, times: Vec<f64>, how: &str) {
        if times.len() < 2 {
            self.notify(&t("beatcut.tooFew"), true);
            return;
        }
        let count = times.len();
        self.flush_commit();
        self.apply(Command::SetMediaCuts {
            media_id: media.id.clone(),
            cuts: Some(CutMarks {
                times,
                hidden: false,
                // A film's flashes and punches stay, if the song is one.
                ..media.cuts.clone().unwrap_or_default()
            }),
        });
        log::info!("beat cut: {count} cuts on {} by {how}", media.name);
        self.notify(&tf("beatcut.done", &[&count]), false);
    }

    /// Every beat of every grid the timeline's sounding clips carry, in
    /// timeline seconds, in order.
    pub(super) fn song_beats(&self) -> Vec<SongBeat> {
        let mut out = Vec::new();
        for clip in &self.timeline().clips {
            let Some(media) = self.project().media_by_id(&clip.media_id) else {
                continue;
            };
            let sounding = match clip.kind {
                model::ClipKind::Audio => true,
                model::ClipKind::Video => media.has_audio && clip.muted != Some(true),
                _ => false,
            };
            let Some(grid) = media.beats.as_ref().filter(|_| sounding) else {
                continue;
            };
            let per_bar = i64::from(grid.per_bar.max(1));
            let sections = grid.sections();
            for (index, beat) in grid.beats.iter().enumerate() {
                let from = index as i64 - grid.first;
                let time = beat + grid.offset;
                if let Some(at) = timeline_of(clip, time) {
                    out.push(SongBeat {
                        at,
                        bar: from.rem_euclid(per_bar) == 0,
                        index: from,
                        level: grid.level_at(&sections, time),
                    });
                }
            }
        }
        out.sort_by(|a, b| a.at.total_cmp(&b.at));
        out.dedup_by(|b, a| (b.at - a.at).abs() < 1e-4);
        out
    }

    /// The song's beat in seconds, as its grid's beats are spaced.
    fn song_beat_seconds(beats: &[SongBeat]) -> Option<f64> {
        if beats.len() < 2 {
            return None;
        }
        let mut gaps: Vec<f64> = beats.windows(2).map(|pair| pair[1].at - pair[0].at).collect();
        gaps.sort_by(f64::total_cmp);
        Some(gaps[gaps.len() / 2]).filter(|gap| *gap > 0.05)
    }

    /// The moments of `every` within `from..to`, in the song's `part`.
    fn beats_within(beats: &[SongBeat], every: Every, part: Part, from: f64, to: f64) -> Vec<f64> {
        let Some(beat) = Self::song_beat_seconds(beats) else {
            return Vec::new();
        };
        let inside = |at: f64| at >= from - 1e-6 && at < to - 1e-6;
        let mut out: Vec<f64> = beats
            .iter()
            .filter(|b| part.takes(b.level))
            .filter(|b| match every {
                Every::Bar => b.bar,
                Every::Other => b.index.rem_euclid(2) == 0,
                Every::Beat | Every::Half => true,
            })
            .map(|b| b.at)
            .collect();
        if every == Every::Half {
            let halves: Vec<f64> = out.iter().map(|at| at + beat / 2.0).collect();
            out.extend(halves);
            out.sort_by(f64::total_cmp);
        }
        out.retain(|at| inside(*at));
        out
    }

    /// The lowest lane above row `floor` that is shown, unlocked and empty
    /// over every span given; a new lane on top when none is.
    fn lane_free_above(&mut self, floor: Option<usize>, spans: &[(f64, f64)], gesture: &str) -> Option<String> {
        let timeline = self.timeline();
        let busy = |track: &Track| {
            timeline.clips.iter().any(|clip| {
                clip.track_id == track.id
                    && spans
                        .iter()
                        .any(|&(from, to)| clip.start < to - 1e-6 && clip.start + clip.duration > from + 1e-6)
            })
        };
        let start = floor.map_or(0, |row| row + 1);
        let found = timeline
            .tracks
            .iter()
            .skip(start)
            .find(|track| track.visible && !self.locked(&track.id) && !busy(track))
            .map(|track| track.id.clone());
        match found {
            Some(lane) => Some(lane),
            None => self.apply_in(Some(gesture), Command::AddTrack { bottom: false }),
        }
    }

    /// Fork: white frames on `lane` over `spans`, each fading from
    /// `strength` to nothing; how many were laid.
    fn lay_flashes(&mut self, lane: &str, spans: &[(f64, f64)], strength: f64, gesture: &str) -> usize {
        let style = ShapeStyle {
            kind: ShapeKind::Square,
            width: 2.2,
            height: 1.2,
            fill: "#ffffff".into(),
            ..ShapeStyle::default()
        };
        let mut laid = 0;
        for &(at, end) in spans {
            let Some(id) = self.apply_in(
                Some(gesture),
                Command::AddShapeClip {
                    track_id: Some(lane.to_owned()),
                    above: false,
                    start: at,
                    style: Some(style.clone()),
                    duration: Some(end - at),
                    name: t("beatfx.flashName"),
                },
            ) else {
                continue;
            };
            for (key_at, value) in [(0.0, strength), (1.0, 0.0)] {
                self.apply_in(
                    Some(gesture),
                    Command::SetClipKey {
                        clip_id: id.clone(),
                        property: KeyProperty::Opacity,
                        at: key_at,
                        value,
                        ease: KeyEase::LINEAR,
                    },
                );
            }
            laid += 1;
        }
        laid
    }

    // ── a template from an edit ──

    /// Fork: an edit made a template of itself: over its clip, white frames
    /// where it flashes and Impact layers where it punches in, each on a
    /// lane of its own at the top, with an empty lane under them for the
    /// scenes - its cuts staying the gaps the Scenes sheet fills. Needs the
    /// edit's cuts read first (the Cuts sheet). One undo step.
    pub fn cuts_template(&mut self) {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            self.notify(&t("template.pickEdit"), true);
            return;
        };
        let Some(marks) = self
            .project()
            .media_by_id(&clip.media_id)
            .and_then(|media| media.cuts.clone())
            .filter(|_| clip.kind == model::ClipKind::Video)
        else {
            self.notify(&t("template.readFirst"), true);
            return;
        };
        let frame = self.frame_seconds();
        let on_timeline = |times: &[f64]| -> Vec<f64> {
            let mut out: Vec<f64> = times.iter().filter_map(|&time| timeline_of(&clip, time)).collect();
            out.sort_by(f64::total_cmp);
            out
        };
        let flashes = on_timeline(&marks.flashes);
        let punches = on_timeline(&marks.punches);
        if flashes.is_empty() && punches.is_empty() {
            self.notify(&t("template.nothing"), true);
            return;
        }
        // Each hit runs to its length, or to the next of its kind.
        let spans_of = |times: &[f64], length: f64| -> Vec<(f64, f64)> {
            times
                .iter()
                .enumerate()
                .map(|(index, &at)| {
                    let end = times.get(index + 1).map_or(at + length, |next| next.min(at + length));
                    (at, end.max(at + frame))
                })
                .collect()
        };
        let gesture = format!("template {}", self.revision);
        self.flush_commit();
        // The scenes' lane first, so a fill finds it under the hits.
        if self.apply_in(Some(&gesture), Command::AddTrack { bottom: false }).is_none() {
            return;
        }
        let mut flashed = 0;
        if !flashes.is_empty() {
            let Some(lane) = self.apply_in(Some(&gesture), Command::AddTrack { bottom: false }) else {
                return;
            };
            flashed = self.lay_flashes(&lane, &spans_of(&flashes, 3.0 * frame), 0.85, &gesture);
        }
        let mut punched = 0;
        if !punches.is_empty() {
            let Some(lane) = self.apply_in(Some(&gesture), Command::AddTrack { bottom: false }) else {
                return;
            };
            for (at, end) in spans_of(&punches, PUNCH_SECONDS) {
                let Some(id) = self.apply_in(
                    Some(&gesture),
                    Command::AddLayerClip {
                        track_id: Some(lane.clone()),
                        start: at,
                        duration: Some(end - at),
                        effect_id: IMPACT.to_owned(),
                        name: t("template.punchName"),
                        sound: false,
                    },
                ) else {
                    continue;
                };
                let Some(chain) = self.clip(&id).map(|layer| layer.video_effects.clone()) else {
                    continue;
                };
                let chain: Vec<AppliedFilter> = chain
                    .into_iter()
                    .map(|mut link| {
                        if link.id == IMPACT {
                            for (key, value) in [("amount", 30.0), ("length", 0.35), ("punch", 45.0), ("blur", 40.0)] {
                                link.params.insert(key.into(), value);
                            }
                        }
                        link
                    })
                    .collect();
                self.apply_in(
                    Some(&gesture),
                    Command::UpdateClip {
                        clip_id: id,
                        patch: ClipPatch {
                            video_effects: Some(chain),
                            ..ClipPatch::default()
                        },
                    },
                );
                punched += 1;
            }
        }
        self.end_gesture();
        log::info!("template: {flashed} flashes, {punched} punches over {}", clip.name);
        self.notify(&tf("template.done", &[&flashed, &punched]), false);
    }

    fn track_index(&self, track_id: &str) -> Option<usize> {
        self.timeline().tracks.iter().position(|track| track.id == track_id)
    }

    fn end_gesture(&mut self) {
        if let Some(session) = self.session.as_mut() {
            session.end_gesture();
        }
    }

    /// The selected clips the beat tools work on: pictures on unlocked lanes.
    fn beat_targets_selected(&self) -> Vec<Clip> {
        self.selection
            .iter()
            .filter_map(|id| self.clip(id).cloned())
            .filter(|clip| {
                matches!(clip.kind, model::ClipKind::Video | model::ClipKind::Image) && !self.locked(&clip.track_id)
            })
            .collect()
    }

    // ── Freisteller ──

    /// Shows the selected shot's people first: `frames` before its start
    /// they appear over the shot before it, white for one frame (at
    /// `white`, 0 to 1), then over-exposed by `stops` coming down to their
    /// own light at the cut.
    pub fn reveal_add(&mut self, frames: i32, stops: f32, white: f32) {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            self.notify(&t("reveal.pickOne"), true);
            return;
        };
        if clip.kind != model::ClipKind::Video || self.locked(&clip.track_id) {
            self.notify(&t("reveal.pickVideo"), true);
            return;
        }
        if reveal_part(&clip).is_some() {
            self.notify(&t("reveal.isReveal"), true);
            return;
        }
        let frame = self.frame_seconds();
        let lead = f64::from(frames.clamp(1, 96)) * frame;
        let rate = clip
            .speed_curve
            .as_deref()
            .and_then(|points| points.first().map(|point| point.speed))
            .unwrap_or(clip.speed)
            .max(1e-3);
        let start = clip.start - lead;
        let source = clip.source_start - lead * rate;
        if start < -1e-6 {
            self.notify(&t("reveal.tooEarly"), true);
            return;
        }
        if source < -1e-6 {
            self.notify(&t("reveal.noFootage"), true);
            return;
        }
        let gesture = format!("reveal {}", self.revision);
        self.flush_commit();

        let mut figure = clip.clone();
        figure.start = start.max(0.0);
        figure.duration = lead;
        figure.source_start = source.max(0.0);
        figure.speed = rate;
        figure.speed_curve = None;
        // Its look at the cut: a keyed property holds where the shot starts.
        figure.scale = first_value(&clip, KeyProperty::Scale, clip.scale);
        figure.offset_x = first_value(&clip, KeyProperty::OffsetX, clip.offset_x);
        figure.offset_y = first_value(&clip, KeyProperty::OffsetY, clip.offset_y);
        figure.rotation = first_value(&clip, KeyProperty::Rotation, clip.rotation);
        figure.opacity = 1.0;
        figure.keys.clear();
        figure.fade_in = 0.0;
        figure.fade_out = 0.0;
        figure.volume = 0.0;
        figure.muted = Some(true);
        figure.cutout = Some(Cutout {
            mode: CutoutMode::Auto,
            subject: Subject::Person,
            feather: REVEAL_FEATHER,
            strokes: Vec::new(),
        });
        let after_white = 1.0 / f64::from(frames.max(1));
        figure.video_effects = vec![exposure_link(
            &[(after_white, f64::from(stops)), (1.0, 0.0)],
            KeyEase::IN_OUT,
        )];
        figure.name = format!("{} · {}", t("reveal.figure"), clip.name);

        let floor = self.track_index(&clip.track_id);
        let Some(lane) = self.lane_free_above(floor, &[(figure.start, clip.start)], &gesture) else {
            self.end_gesture();
            return;
        };
        let Some(placed) = self.place_copy(&figure, &lane, figure.start, Some(&gesture)) else {
            self.end_gesture();
            return;
        };
        self.rename(&placed, &figure.name, &gesture);

        let mut flash = figure.clone();
        flash.duration = frame.min(lead);
        flash.opacity = f64::from(white).clamp(0.0, 1.0);
        flash.video_effects = vec![{
            let mut link = AppliedFilter::new(ADJUST);
            link.params = white_params();
            link
        }];
        flash.name = format!("{} · {}", t("reveal.white"), clip.name);
        let floor = self.track_index(&lane);
        if let Some(lane) = self.lane_free_above(floor, &[(flash.start, flash.start + flash.duration)], &gesture)
            && let Some(id) = self.place_copy(&flash, &lane, flash.start, Some(&gesture))
        {
            self.rename(&id, &flash.name, &gesture);
        }
        self.end_gesture();
        self.selection = vec![clip.id];
        log::info!("reveal: {frames} frames into {}", clip.name);
    }

    fn rename(&mut self, id: &str, name: &str, gesture: &str) {
        self.apply_in(
            Some(gesture),
            Command::UpdateClip {
                clip_id: id.to_owned(),
                patch: ClipPatch {
                    name: Some(name.to_owned()),
                    ..ClipPatch::default()
                },
            },
        );
    }

    /// Every Freisteller of the timeline made `stops` over-exposed and
    /// `white` white (0 to 1), as one undo step.
    pub fn reveal_apply_all(&mut self, stops: f32, white: f32) {
        let parts: Vec<(Clip, RevealPart)> = self
            .timeline()
            .clips
            .iter()
            .filter_map(|clip| reveal_part(clip).map(|part| (clip.as_ref().clone(), part)))
            .filter(|(clip, _)| !self.locked(&clip.track_id))
            .collect();
        if parts.is_empty() {
            self.notify(&t("reveal.none"), true);
            return;
        }
        let mut commands = Vec::new();
        for (clip, part) in &parts {
            match part {
                RevealPart::White => commands.push(Command::UpdateClip {
                    clip_id: clip.id.clone(),
                    patch: ClipPatch {
                        opacity: Some(f64::from(white).clamp(0.0, 1.0)),
                        ..ClipPatch::default()
                    },
                }),
                RevealPart::Figure => {
                    let mut chain = clip.video_effects.clone();
                    for link in chain.iter_mut().filter(|link| link.id == EXPOSURE) {
                        if let Some(keys) = link.keys.get_mut("stops")
                            && let Some(top) = keys.iter_mut().max_by(|a, b| a.value.total_cmp(&b.value))
                        {
                            top.value = f64::from(stops);
                        }
                    }
                    commands.push(Command::UpdateClip {
                        clip_id: clip.id.clone(),
                        patch: ClipPatch {
                            video_effects: Some(chain),
                            ..ClipPatch::default()
                        },
                    });
                }
            }
        }
        self.flush_commit();
        let gesture = format!("reveal all {}", self.revision);
        self.apply_in(Some(&gesture), Command::Batch { commands });
        self.end_gesture();
        self.notify(&tf("reveal.changed", &[&parts.len()]), false);
    }

    /// Every Freisteller part of the timeline selected, for changing them
    /// together in the inspector.
    pub fn reveal_select_all(&mut self) {
        let ids: Vec<String> = self
            .timeline()
            .clips
            .iter()
            .filter(|clip| reveal_part(clip).is_some())
            .map(|clip| clip.id.clone())
            .collect();
        if ids.is_empty() {
            self.notify(&t("reveal.none"), true);
            return;
        }
        self.selection = ids;
    }

    /// Takes away the Freisteller that leads into the selected clip: the
    /// cut-out clips of the same footage that end where it starts.
    pub fn reveal_remove(&mut self) {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            return;
        };
        let frame = self.frame_seconds();
        let clips = &self.timeline().clips;
        // The people that end where the clip starts, of the same footage,
        // and the white frames that start with them.
        let figures: Vec<&Clip> = clips
            .iter()
            .map(|other| other.as_ref())
            .filter(|other| {
                reveal_part(other) == Some(RevealPart::Figure)
                    && other.media_id == clip.media_id
                    && (clip.start - (other.start + other.duration)).abs() < frame / 2.0
            })
            .collect();
        let mut ids: Vec<String> = figures.iter().map(|figure| figure.id.clone()).collect();
        ids.extend(
            clips
                .iter()
                .filter(|other| {
                    reveal_part(other) == Some(RevealPart::White)
                        && other.media_id == clip.media_id
                        && figures.iter().any(|figure| (figure.start - other.start).abs() < frame / 2.0)
                })
                .map(|other| other.id.clone()),
        );
        if ids.is_empty() {
            self.notify(&t("reveal.noneHere"), true);
            return;
        }
        self.flush_commit();
        self.apply_in(
            None,
            Command::RemoveClips {
                clip_ids: ids,
                ripple: false,
            },
        );
    }

    // ── beat effects ──

    /// Puts `kind` - "flash", "exposure", "strobe", "zoom" or "shake" - on
    /// the beats `every` names within the selected clips, as one undo step.
    /// `strength` is 0 to 100; `decay` how many frames a hit takes to fade.
    pub fn beatfx_add(&mut self, kind: &str, every: &str, part: &str, strength: f32, decay: i32) {
        let targets = self.beat_targets_selected();
        if targets.is_empty() {
            self.notify(&t("beatfx.pickClips"), true);
            return;
        }
        let beats = self.song_beats();
        let Some(beat) = Self::song_beat_seconds(&beats) else {
            self.notify(&t("beatfx.noBeats"), true);
            return;
        };
        let every = Every::parse(every);
        let part = Part::parse(part);
        // A grid found before loudness was kept knows no parts.
        if part != Part::All
            && !self.timeline().clips.iter().any(|clip| {
                self.sounding_media(clip)
                    .and_then(|media| media.beats.as_ref())
                    .is_some_and(|grid| !grid.loudness.is_empty())
            })
        {
            self.notify(&t("beatcut.detectAgain"), true);
            return;
        }
        let frame = self.frame_seconds();
        let strength = f64::from(strength.clamp(0.0, 100.0)) / 100.0;
        let decay = f64::from(decay.clamp(1, 48)) * frame;
        let gesture = format!("beat fx {}", self.revision);
        self.flush_commit();
        let mut hits = 0usize;
        match kind {
            "flash" => {
                let mut spans = Vec::new();
                for clip in &targets {
                    for at in Self::beats_within(&beats, every, part, clip.start, clip.start + clip.duration) {
                        spans.push((at, at + decay));
                    }
                }
                spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                spans.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-4);
                if spans.is_empty() {
                    self.notify(&t("beatfx.noneInside"), true);
                    return;
                }
                // Over the clips flashed, never under them.
                let floor = targets
                    .iter()
                    .filter_map(|clip| self.track_index(&clip.track_id))
                    .max();
                let Some(lane) = self.lane_free_above(floor, &spans, &gesture) else {
                    return;
                };
                hits += self.lay_flashes(&lane, &spans, strength, &gesture);
            }
            "exposure" | "strobe" | "zoom" | "shake" => {
                let mut commands = Vec::new();
                for clip in &targets {
                    let length = clip.duration.max(frame);
                    let at_of = |time: f64| ((time - clip.start) / length).clamp(0.0, 1.0);
                    let moments =
                        Self::beats_within(&beats, every, part, clip.start, clip.start + clip.duration);
                    if moments.is_empty() && kind != "shake" {
                        continue;
                    }
                    match kind {
                        "exposure" | "strobe" => {
                            let peak = if kind == "exposure" { 4.0 * strength } else { 3.0 * strength };
                            let mut keys: Vec<(f64, f64)> = vec![(0.0, 0.0)];
                            for &time in &moments {
                                let before = time - frame;
                                if before > clip.start + 1e-6 && at_of(before) > keys.last().map_or(0.0, |k| k.0) + 1e-9 {
                                    keys.push((at_of(before), 0.0));
                                }
                                keys.push((at_of(time), peak));
                                if kind == "strobe" {
                                    // Held bright, then off at once.
                                    keys.push((at_of(time + decay - frame), peak));
                                }
                                keys.push((at_of(time + decay), 0.0));
                            }
                            // Hits closer than their fade cut each other short.
                            keys.sort_by(|a, b| a.0.total_cmp(&b.0));
                            keys.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-9);
                            let ease = if kind == "strobe" { KeyEase::LINEAR } else { KeyEase::OUT };
                            let mut chain: Vec<AppliedFilter> = clip
                                .video_effects
                                .iter()
                                .filter(|link| !(link.id == EXPOSURE && link.is_keyed("stops")))
                                .cloned()
                                .collect();
                            chain.push(exposure_link(&keys, ease));
                            commands.push(Command::UpdateClip {
                                clip_id: clip.id.clone(),
                                patch: ClipPatch {
                                    video_effects: Some(chain),
                                    ..ClipPatch::default()
                                },
                            });
                        }
                        "zoom" => {
                            let base = clip.scale;
                            let punched = base * (1.0 + 0.4 * strength);
                            commands.push(Command::ClearClipKeys {
                                clip_id: clip.id.clone(),
                                property: KeyProperty::Scale,
                            });
                            let mut keys: Vec<(f64, f64, KeyEase)> = vec![(0.0, base, KeyEase::OUT)];
                            for &time in &moments {
                                let before = time - frame;
                                if before > clip.start + 1e-6 {
                                    keys.push((at_of(before), base, KeyEase::OUT));
                                }
                                keys.push((at_of(time), punched, KeyEase::LINEAR));
                                keys.push((at_of(time + decay), base, KeyEase::OUT));
                            }
                            keys.sort_by(|a, b| a.0.total_cmp(&b.0));
                            keys.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-6);
                            for (at, value, ease) in keys {
                                commands.push(Command::SetClipKey {
                                    clip_id: clip.id.clone(),
                                    property: KeyProperty::Scale,
                                    at,
                                    value,
                                    ease,
                                });
                            }
                        }
                        _ => {
                            // The shake on the song's own beat: its tempo,
                            // and its hits moved onto the grid's.
                            let tempo = 60.0 / beat;
                            let anchor = beats
                                .iter()
                                .map(|b| b.at)
                                .min_by(|a, b| (a - clip.start).abs().total_cmp(&(b - clip.start).abs()))
                                .unwrap_or(clip.start);
                            let phase = (clip.start - anchor).rem_euclid(beat);
                            let mut link = AppliedFilter::new(SHAKE);
                            link.params.insert("bpm".into(), tempo.clamp(40.0, 240.0));
                            link.params.insert("amount".into(), (100.0 * strength).round());
                            link.params.insert("phase".into(), phase);
                            let mut chain: Vec<AppliedFilter> =
                                clip.video_effects.iter().filter(|link| link.id != SHAKE).cloned().collect();
                            chain.push(link);
                            commands.push(Command::UpdateClip {
                                clip_id: clip.id.clone(),
                                patch: ClipPatch {
                                    video_effects: Some(chain),
                                    ..ClipPatch::default()
                                },
                            });
                        }
                    }
                    hits += moments.len().max(1);
                }
                if commands.is_empty() {
                    self.notify(&t("beatfx.noneInside"), true);
                    return;
                }
                self.apply_in(Some(&gesture), Command::Batch { commands });
            }
            _ => return,
        }
        self.end_gesture();
        log::info!("beat fx: {kind} on {hits} beats");
        self.notify(&tf("beatfx.added", &[&hits]), false);
    }

    /// Takes the beat effects off the selected clips: their keyed
    /// Exposure, their Beat Shake, their scale keys, and the flashes over
    /// them.
    pub fn beatfx_clear(&mut self) {
        let targets = self.beat_targets_selected();
        if targets.is_empty() {
            self.notify(&t("beatfx.pickClips"), true);
            return;
        }
        let flash_name = t("beatfx.flashName");
        let mut commands = Vec::new();
        for clip in &targets {
            let chain: Vec<AppliedFilter> = clip
                .video_effects
                .iter()
                .filter(|link| !(link.id == EXPOSURE && link.is_keyed("stops")) && link.id != SHAKE)
                .cloned()
                .collect();
            if chain.len() != clip.video_effects.len() {
                commands.push(Command::UpdateClip {
                    clip_id: clip.id.clone(),
                    patch: ClipPatch {
                        video_effects: Some(chain),
                        ..ClipPatch::default()
                    },
                });
            }
            if clip.keys.iter().any(|key| key.property == KeyProperty::Scale) {
                commands.push(Command::ClearClipKeys {
                    clip_id: clip.id.clone(),
                    property: KeyProperty::Scale,
                });
            }
        }
        let flashes: Vec<String> = self
            .timeline()
            .clips
            .iter()
            .filter(|shape| {
                shape.kind == model::ClipKind::Shape
                    && shape.name == flash_name
                    && targets
                        .iter()
                        .any(|clip| shape.start >= clip.start - 1e-6 && shape.start < clip.start + clip.duration)
            })
            .map(|shape| shape.id.clone())
            .collect();
        if !flashes.is_empty() {
            commands.push(Command::RemoveClips {
                clip_ids: flashes,
                ripple: false,
            });
        }
        if commands.is_empty() {
            return;
        }
        self.flush_commit();
        self.apply_in(None, Command::Batch { commands });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beats(n: usize, gap: f64) -> Vec<SongBeat> {
        (0..n)
            .map(|i| SongBeat {
                at: i as f64 * gap,
                bar: i % 4 == 0,
                index: i as i64,
                level: if i < 8 { 0 } else { 2 },
            })
            .collect()
    }

    #[test]
    fn beats_within_picks_by_every() {
        let b = beats(17, 0.5);
        let all = Part::All;
        assert_eq!(Studio::beats_within(&b, Every::Beat, all, 1.0, 3.0), vec![1.0, 1.5, 2.0, 2.5]);
        assert_eq!(Studio::beats_within(&b, Every::Bar, all, 0.0, 8.0), vec![0.0, 2.0, 4.0, 6.0]);
        assert_eq!(Studio::beats_within(&b, Every::Other, all, 0.9, 3.0), vec![1.0, 2.0]);
        assert_eq!(Studio::beats_within(&b, Every::Half, all, 1.0, 2.0), vec![1.0, 1.25, 1.5, 1.75]);
    }

    #[test]
    fn beats_within_keeps_to_the_part() {
        let b = beats(17, 0.5);
        assert_eq!(Studio::beats_within(&b, Every::Bar, Part::Quiet, 0.0, 8.0), vec![0.0, 2.0]);
        assert_eq!(Studio::beats_within(&b, Every::Bar, Part::Loud, 0.0, 8.0), vec![4.0, 6.0]);
        assert!(Studio::beats_within(&b, Every::Bar, Part::Mid, 0.0, 8.0).is_empty());
    }

    #[test]
    fn patterns_read_as_typed() {
        assert_eq!(parse_pattern("2"), vec![2.0]);
        assert_eq!(parse_pattern("2 2 1 1"), vec![2.0, 2.0, 1.0, 1.0]);
        assert_eq!(parse_pattern("2-2-1-1"), vec![2.0, 2.0, 1.0, 1.0]);
        assert_eq!(parse_pattern("4·2·1·1"), vec![4.0, 2.0, 1.0, 1.0]);
        assert_eq!(parse_pattern("1 0,5 0,5"), vec![1.0, 0.5, 0.5]);
        assert_eq!(parse_pattern("2,2,1,1"), vec![2.0, 2.0, 1.0, 1.0]);
        assert!(parse_pattern("los").is_empty());
    }

    #[test]
    fn white_is_told_from_figure() {
        let mut clip = Clip {
            kind: model::ClipKind::Video,
            ..Clip::default()
        };
        clip.cutout = Some(Cutout {
            mode: CutoutMode::Auto,
            subject: Subject::Person,
            feather: 0.005,
            strokes: Vec::new(),
        });
        assert_eq!(reveal_part(&clip), None);
        clip.video_effects = vec![exposure_link(&[(0.2, 3.5), (1.0, 0.0)], KeyEase::IN_OUT)];
        assert_eq!(reveal_part(&clip), Some(RevealPart::Figure));
        let mut white = AppliedFilter::new(ADJUST);
        white.params = white_params();
        clip.video_effects = vec![white];
        assert_eq!(reveal_part(&clip), Some(RevealPart::White));
    }
}
