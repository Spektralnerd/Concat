// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Spektralnerd (fork of jub0t/Concat)

//! Fork: the phone's "On the clip" sheet - everything acting on the
//! selected clip, a line each, and the sheet its settings are on. What
//! acts is the project's to say (`concat_project::overview`); here it is
//! worded, numbered in the interface's language, and given its way there.

use concat_project::model::KeyProperty;
use concat_project::overview::{Edge, Touch, touches};

use super::*;

/// The colour link the Adjust sheet edits.
const ADJUST: &str = "concat.adjust";

impl Studio {
    /// The lines of the "On the clip" sheet for the one clip selected; none
    /// for no clip, or several.
    pub(super) fn clip_overview(&self) -> Vec<ClipOverviewData> {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            return Vec::new();
        };
        let catalogue = Catalogue::builtin();
        let name = |id: &str| {
            catalogue
                .packages()
                .find(|package| package.answers_to(id))
                .map(|package| package.manifest.effect.name.clone())
                .unwrap_or_else(|| label_of(id))
        };
        let found = touches(self.timeline(), &clip);
        let layer = matches!(
            clip.kind,
            model::ClipKind::Layer | model::ClipKind::Transition | model::ClipKind::SoundLayer
        );
        // Where its place, size and see-through are set: a text's sheet has
        // its Position, a layer's sheet its strength, and the Edit sheet
        // the rest's Transform.
        let (placing, focus) = match clip.kind {
            model::ClipKind::Text => ("clip-text", ""),
            _ if layer => ("clip-layer", ""),
            _ => ("clip-video", "transform"),
        };
        // Down as well as across: one Position line for both.
        let down = found.iter().find_map(|touch| match touch {
            Touch::Keys {
                property: KeyProperty::OffsetY,
                count,
                first,
                last,
            } => Some((*count, *first, *last)),
            _ => None,
        });
        let mut lines = Vec::new();
        for touch in found {
            let line = match touch {
                Touch::Keys {
                    property: KeyProperty::OffsetX,
                    count,
                    first,
                    last,
                } => {
                    let mut ways = vec![moved(
                        first,
                        last,
                        "overview.movesRight",
                        "overview.movesLeft",
                    )];
                    if let Some((_, top, bottom)) = down {
                        ways.push(moved(top, bottom, "overview.movesDown", "overview.movesUp"));
                    }
                    let keys = tf(
                        "overview.keys",
                        &[&count.max(down.map_or(0, |(n, _, _)| n))],
                    );
                    line(
                        Glyph::Keyframe,
                        t("overview.position"),
                        format!("{} · {keys}", ways.join(", ")),
                    )
                    .opens(placing, focus)
                    .clears(if down.is_some() {
                        "offsetX,offsetY"
                    } else {
                        "offsetX"
                    })
                }
                Touch::Keys {
                    property: KeyProperty::OffsetY,
                    count,
                    first,
                    last,
                } => {
                    if found_across(&clip) {
                        continue;
                    }
                    let way = moved(first, last, "overview.movesDown", "overview.movesUp");
                    line(
                        Glyph::Keyframe,
                        t("overview.position"),
                        format!("{way} · {}", tf("overview.keys", &[&count])),
                    )
                    .opens(placing, focus)
                    .clears("offsetY")
                }
                Touch::Keys {
                    property: KeyProperty::Scale,
                    count,
                    first,
                    last,
                } => {
                    let way = if last >= first {
                        t("overview.zoomsIn")
                    } else {
                        t("overview.zoomsOut")
                    };
                    let by = if first.abs() > 1e-9 {
                        last / first
                    } else {
                        1.0
                    };
                    line(
                        Glyph::Keyframe,
                        t("overview.zoom"),
                        format!(
                            "{way} {}% · {}",
                            percent(by),
                            tf("overview.keys", &[&count])
                        ),
                    )
                    .opens(placing, focus)
                    .clears("scale")
                }
                Touch::Keys {
                    property: KeyProperty::Rotation,
                    count,
                    first,
                    last,
                } => line(
                    Glyph::Rotate,
                    t("overview.rotation"),
                    format!(
                        "{}° → {}° · {}",
                        short(first),
                        short(last),
                        tf("overview.keys", &[&count])
                    ),
                )
                .opens(placing, focus)
                .clears("rotation"),
                Touch::Keys {
                    property: KeyProperty::Opacity,
                    count,
                    first,
                    last,
                } => {
                    let way = if last >= first {
                        t("overview.fadesIn")
                    } else {
                        t("overview.fadesOut")
                    };
                    line(
                        Glyph::Eye,
                        t("overview.opacity"),
                        format!("{way} · {}", tf("overview.keys", &[&count])),
                    )
                    .opens(placing, focus)
                    .clears("opacity")
                }
                Touch::Keys { count, .. } => line(
                    Glyph::Volume,
                    t("overview.volume"),
                    format!(
                        "{} · {}",
                        t("overview.animated"),
                        tf("overview.keys", &[&count])
                    ),
                )
                .opens("clip-audio", "")
                .clears("volume"),
                Touch::Opacity(value) => line(
                    Glyph::Eye,
                    if layer {
                        t("clipInspector.strength")
                    } else {
                        t("overview.opacity")
                    },
                    format!("{}%", percent(value)),
                )
                .opens(placing, focus),
                Touch::Flip { across, down } => {
                    let mut ways = Vec::new();
                    if across {
                        ways.push(t("overview.flipAcross"));
                    }
                    if down {
                        ways.push(t("overview.flipDown"));
                    }
                    line(Glyph::FlipH, t("overview.flip"), ways.join(", "))
                        .opens("clip-video", "blend")
                }
                Touch::Blend(mode) => {
                    let shown = match mode.as_str() {
                        "multiply" | "screen" | "add" | "lighten" | "darken" => {
                            t(&format!("clipInspector.{mode}"))
                        }
                        _ => mode.clone(),
                    };
                    line(Glyph::Copy, t("overview.blend"), shown).opens("clip-video", "blend")
                }
                Touch::Crop => line(Glyph::Frame, t("clipInspector.crop"), String::new())
                    .opens("clip-video", "crop"),
                Touch::Stabilize => line(Glyph::Hand, t("clipInspector.stabilize"), String::new())
                    .opens("clip-video", "stabilize"),
                Touch::Follow { zoom } => line(
                    Glyph::Pointer,
                    t("clipInspector.follow"),
                    tf("overview.zoomAt", &[&short(zoom)]),
                )
                .opens("clip-video", "follow"),
                Touch::Cutout => line(
                    Glyph::Wand,
                    t("clipInspector.removeBackground"),
                    String::new(),
                )
                .opens("clip-video", "cutout"),
                Touch::Masks(count) => {
                    let detail = if count > 1 {
                        count.to_string()
                    } else {
                        String::new()
                    };
                    line(Glyph::MaskCircle, t("mask.title"), detail).opens("clip-mask", "")
                }
                Touch::Speed { speed, curve } => {
                    let detail = if curve {
                        t("overview.curve")
                    } else {
                        format!("{}×", short(speed))
                    };
                    let glyph = if curve {
                        Glyph::SpeedCurve
                    } else {
                        Glyph::SpeedConstant
                    };
                    line(glyph, t("common.speed"), detail).opens("clip-speed", "")
                }
                Touch::Smooth { factor, method } => line(
                    Glyph::Clock,
                    t("overview.smooth"),
                    format!("{factor}× {}", method.to_uppercase()),
                )
                .opens("clip-speed", ""),
                Touch::Enhanced => line(Glyph::Maximize, t("overview.enhanced"), String::new())
                    .opens("clip-enhance", ""),
                Touch::Motion { enter, exit, cycle } => {
                    let mut parts = Vec::new();
                    if enter {
                        parts.push(t("motion.in"));
                    }
                    if exit {
                        parts.push(t("motion.out"));
                    }
                    if cycle {
                        parts.push(t("motion.loop"));
                    }
                    line(Glyph::CirclePlay, t("motion.animate"), parts.join(" · "))
                        .opens("clip-animate", "")
                }
                Touch::Effect { id, on, keyed, .. } => {
                    let detail = if !on {
                        t("overview.off")
                    } else if keyed {
                        t("overview.animated")
                    } else {
                        String::new()
                    };
                    let mut line = if id == ADJUST {
                        line(Glyph::Sun, t("overview.adjusted"), detail).opens("clip-adjust", "")
                    } else {
                        line(Glyph::Sparkle, name(id.as_str()), detail).opens("clip-effects", "")
                    };
                    line.off = !on;
                    line
                }
                Touch::Fades { fade_in, fade_out } => {
                    let mut parts = Vec::new();
                    if fade_in > 0.0 {
                        parts.push(tf("overview.fadeIn", &[&short(fade_in)]));
                    }
                    if fade_out > 0.0 {
                        parts.push(tf("overview.fadeOut", &[&short(fade_out)]));
                    }
                    let (title, sheet) = match clip.kind {
                        model::ClipKind::Video | model::ClipKind::Audio => {
                            (t("overview.fades"), "clip-audio")
                        }
                        _ if layer => (t("clipInspector.ramps"), "clip-layer"),
                        // Dragged on the lane: no sheet has them.
                        _ => (t("overview.fades"), ""),
                    };
                    line(Glyph::Eye, title, parts.join(" · ")).opens(sheet, "")
                }
                Touch::Muted => line(Glyph::VolumeOff, t("overview.volume"), t("overview.muted"))
                    .opens("clip-audio", ""),
                Touch::Volume(value) => line(
                    Glyph::Volume,
                    t("overview.volume"),
                    format!("{}%", percent(value)),
                )
                .opens("clip-audio", ""),
                Touch::AudioEffect { id, on, .. } => {
                    let detail = if on { String::new() } else { t("overview.off") };
                    let mut line = line(Glyph::Waveform, name(id.as_str()), detail)
                        .opens("clip-audio-effects", "");
                    line.off = !on;
                    line
                }
                Touch::Voice => line(Glyph::Mic, t("overview.voice"), String::new())
                    .opens("clip-audio-effects", ""),
                Touch::TransitionIn { id } => line(
                    Glyph::Transition,
                    t("overview.transitionIn"),
                    name(id.as_str()),
                )
                .opens("transitions", ""),
                Touch::TransitionClip { clip, id, at } => {
                    let title = match at {
                        Edge::Start => t("overview.transitionIn"),
                        Edge::End => t("overview.transitionOut"),
                        Edge::Within => t("overview.transitionOver"),
                    };
                    // Its knobs are its chain's: the Effects sheet.
                    let mut line =
                        line(Glyph::Transition, title, name(id.as_str())).opens("clip-effects", "");
                    line.clip = clip.into();
                    line
                }
                Touch::Layer { clip, ids } => {
                    let names: Vec<String> = ids.iter().map(|id| name(id.as_str())).collect();
                    // An adjustment layer is graded on the colour sheet.
                    let sheet = if ids.first().is_some_and(|id| id == ADJUST) {
                        "clip-adjust"
                    } else {
                        "clip-effects"
                    };
                    let mut line =
                        line(Glyph::Filter, t("overview.layer"), names.join(", ")).opens(sheet, "");
                    line.clip = clip.into();
                    line
                }
                Touch::Freisteller(count) => line(
                    Glyph::Wand,
                    t("reveal.title"),
                    tf("overview.clips", &[&count]),
                )
                .opens("clip-reveal", ""),
            };
            lines.push(line);
        }
        lines
    }

    /// A line of the sheet picked: the clip it names - a transition's, a
    /// layer's - selected, so the sheet it opens works on that clip.
    pub fn overview_pick(&mut self, clip: &str) {
        if clip.is_empty() || self.clip(clip).is_none() {
            return;
        }
        self.flush_commit();
        self.selection = vec![clip.to_owned()];
    }

    /// A line's cross pressed: every key of those properties - document
    /// names, comma-joined - taken off the selected clip, as one step to
    /// undo. What it rode back to is its constant, the value it held before
    /// it was keyed.
    pub fn overview_clear(&mut self, what: &str) {
        let Some(clip_id) = self.sole_selection() else {
            return;
        };
        let commands: Vec<Command> = what
            .split(',')
            .filter_map(|name| KeyProperty::from_name(name.trim()))
            .map(|property| Command::ClearClipKeys {
                clip_id: clip_id.clone(),
                property,
            })
            .collect();
        if commands.is_empty() {
            return;
        }
        self.flush_commit();
        self.apply(Command::Batch { commands });
    }
}

/// Whether `clip` keys its place across: its Position line then speaks for
/// down too.
fn found_across(clip: &Clip) -> bool {
    clip.is_keyed(KeyProperty::OffsetX)
}

/// A line with no way to its settings yet.
fn line(glyph: Glyph, title: String, detail: String) -> ClipOverviewData {
    ClipOverviewData {
        glyph,
        title: title.into(),
        detail: detail.into(),
        sheet: SharedString::new(),
        focus: SharedString::new(),
        clip: SharedString::new(),
        off: false,
        clear: SharedString::new(),
    }
}

trait Opens {
    /// The sheet its settings are on, and the part of the Edit sheet to
    /// show alone.
    fn opens(self, sheet: &str, focus: &str) -> Self;
    /// A cross that takes these properties' keys off: their document
    /// names, comma-joined.
    fn clears(self, properties: &str) -> Self;
}

impl Opens for ClipOverviewData {
    fn opens(mut self, sheet: &str, focus: &str) -> Self {
        self.sheet = sheet.into();
        self.focus = focus.into();
        self
    }

    fn clears(mut self, properties: &str) -> Self {
        self.clear = properties.into();
        self
    }
}

/// Which way a keyed place goes, worded: `more` when it grows, `less` when
/// it shrinks.
fn moved(first: f64, last: f64, more: &str, less: &str) -> String {
    if last >= first { t(more) } else { t(less) }
}

/// A number short, as the interface's language writes it: two places at
/// most, none it does not need, and a German comma.
fn short(value: f64) -> String {
    let mut text = format!("{value:.2}");
    while text.contains('.') && (text.ends_with('0') || text.ends_with('.')) {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_owned();
    }
    if i18n::current().starts_with("de") {
        text = text.replace('.', ",");
    }
    text
}

/// A share as a whole percentage.
fn percent(share: f64) -> String {
    format!("{}", (share * 100.0).round() as i64)
}
