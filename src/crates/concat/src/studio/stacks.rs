// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Fork: effect packages of one's own, and many clips at once.
//!
//! *Packages* - a clip's whole chain of picture effects, every setting
//! and key in it, kept under a name and laid on other clips with one tap:
//! added to what they have, or in place of it. Kept with the app, not a
//! project, in `fx-stacks.json`, so a look made once serves every edit.
//!
//! *Many at once* - the clips on the selected one's lane, or every clip of
//! its kind, selected together, for the tools that change every selected
//! clip (effects, packages, the inspector's settings).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::*;

/// One package: its name, and the chain it lays on a clip.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FxStack {
    name: String,
    effects: Vec<AppliedFilter>,
}

/// The packages, read once from the app's data, written on each change.
static STACKS: Mutex<Option<Vec<FxStack>>> = Mutex::new(None);

fn stacks_file(dirs: &concat_host::dirs::AppDirs) -> std::path::PathBuf {
    dirs.data.join("fx-stacks.json")
}

fn with_stacks<T>(dirs: &concat_host::dirs::AppDirs, work: impl FnOnce(&mut Vec<FxStack>) -> T) -> T {
    let mut slot = STACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let stacks = slot.get_or_insert_with(|| {
        std::fs::read(stacks_file(dirs))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    work(stacks)
}

fn save_stacks(dirs: &concat_host::dirs::AppDirs, stacks: &[FxStack]) {
    match serde_json::to_vec_pretty(stacks) {
        Ok(bytes) => {
            if let Err(error) = std::fs::create_dir_all(&dirs.data)
                .and_then(|()| std::fs::write(stacks_file(dirs), bytes))
            {
                log::warn!("packages: could not be kept: {error}");
            }
        }
        Err(error) => log::warn!("packages: could not be written: {error}"),
    }
}

/// A name no package has yet: `wanted` itself, or numbered.
fn free_name(stacks: &[FxStack], wanted: &str) -> String {
    let wanted = wanted.trim();
    let base = if wanted.is_empty() { t("stacks.defaultName") } else { wanted.to_owned() };
    if wanted.is_empty() {
        let mut number = stacks.len() + 1;
        loop {
            let name = format!("{base} {number}");
            if !stacks.iter().any(|stack| stack.name == name) {
                return name;
            }
            number += 1;
        }
    }
    base
}

impl Studio {
    /// The packages' names, in the order they were made, for the sheet.
    pub(super) fn stack_names(&self) -> Vec<SharedString> {
        with_stacks(&self.host.dirs, |stacks| {
            stacks.iter().map(|stack| SharedString::from(stack.name.as_str())).collect()
        })
    }

    /// Keeps the selected clip's picture effects as a package named
    /// `name` - one of that name already is replaced.
    pub fn stacks_save(&mut self, name: &str) {
        let Some(clip) = self.sole_selection().and_then(|id| self.clip(&id).cloned()) else {
            self.notify(&t("stacks.pickOne"), true);
            return;
        };
        if clip.video_effects.is_empty() {
            self.notify(&t("stacks.noEffects"), true);
            return;
        }
        let effects = clip.video_effects.clone();
        let count = effects.len();
        let dirs = self.host.dirs.clone();
        let saved = with_stacks(&dirs, |stacks| {
            let name = free_name(stacks, name);
            match stacks.iter_mut().find(|stack| stack.name == name) {
                Some(stack) => stack.effects = effects,
                None => stacks.push(FxStack {
                    name: name.clone(),
                    effects,
                }),
            }
            save_stacks(&dirs, stacks);
            name
        });
        log::info!("packages: kept {count} effects as {saved:?}");
        self.notify(&tf("stacks.saved", &[&saved, &count]), false);
    }

    /// Lays package `index` on every selected clip with a picture: on top
    /// of their effects, or in their place when `replace`. One undo step.
    pub fn stacks_apply(&mut self, index: i32, replace: bool) {
        let Some(stack) = usize::try_from(index)
            .ok()
            .and_then(|index| with_stacks(&self.host.dirs, |stacks| stacks.get(index).cloned()))
        else {
            return;
        };
        let targets: Vec<Clip> = self
            .selection
            .iter()
            .filter_map(|id| self.clip(id).cloned())
            .filter(|clip| {
                !matches!(clip.kind, model::ClipKind::Audio | model::ClipKind::SoundLayer)
                    && !self.locked(&clip.track_id)
            })
            .collect();
        if targets.is_empty() {
            self.notify(&t("stacks.pickClips"), true);
            return;
        }
        let commands: Vec<Command> = targets
            .iter()
            .map(|clip| {
                let mut chain = if replace { Vec::new() } else { clip.video_effects.clone() };
                chain.extend(stack.effects.iter().cloned());
                Command::UpdateClip {
                    clip_id: clip.id.clone(),
                    patch: ClipPatch {
                        video_effects: Some(chain),
                        ..ClipPatch::default()
                    },
                }
            })
            .collect();
        let count = commands.len();
        self.flush_commit();
        self.apply(Command::Batch { commands });
        log::info!("packages: {:?} on {count} clips", stack.name);
        self.notify(&tf("stacks.applied", &[&stack.name, &count]), false);
    }

    /// Forgets package `index`.
    pub fn stacks_remove(&mut self, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let dirs = self.host.dirs.clone();
        let removed = with_stacks(&dirs, |stacks| {
            (index < stacks.len()).then(|| {
                let stack = stacks.remove(index);
                save_stacks(&dirs, stacks);
                stack.name
            })
        });
        if let Some(name) = removed {
            self.notify(&tf("stacks.removed", &[&name]), false);
        }
    }

    /// Every clip on the selected clip's lane, selected.
    pub fn select_lane(&mut self) {
        let Some(lane) = self
            .sole_selection()
            .and_then(|id| self.clip(&id).map(|clip| clip.track_id.clone()))
        else {
            self.notify(&t("select.pickOne"), true);
            return;
        };
        self.flush_commit();
        self.selection = self
            .timeline()
            .clips
            .iter()
            .filter(|clip| clip.track_id == lane)
            .map(|clip| clip.id.clone())
            .collect();
        let count = self.selection.len();
        self.notify(&tf("select.selected", &[&count]), false);
    }

    /// Every clip of the selected clip's kind on an unlocked lane - every
    /// scene, every title - selected.
    pub fn select_similar(&mut self) {
        let Some(kind) = self
            .sole_selection()
            .and_then(|id| self.clip(&id).map(|clip| clip.kind))
        else {
            self.notify(&t("select.pickOne"), true);
            return;
        };
        self.flush_commit();
        self.selection = self
            .timeline()
            .clips
            .iter()
            .filter(|clip| clip.kind == kind && !self.locked(&clip.track_id))
            .map(|clip| clip.id.clone())
            .collect();
        let count = self.selection.len();
        self.notify(&tf("select.selected", &[&count]), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_name_is_kept_or_numbered() {
        let stacks = vec![FxStack {
            name: "Look 1".into(),
            effects: Vec::new(),
        }];
        assert_eq!(free_name(&stacks, "  Neon "), "Neon");
        assert_eq!(free_name(&stacks, "Look 1"), "Look 1");
    }
}
