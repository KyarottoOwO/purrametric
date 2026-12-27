//! What buttons do when it takes more than changing a setting.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::PathBuf;

use chain::message::FoundPlugin;
use chain::{Flow, Plugin};
use futures::channel::oneshot;
use gpui::{prelude::*, *};
use setup::{Problem, State, Task as SetupTask};

use crate::library::Library;
use crate::studio::Studio;
use crate::updates::Updates;

/// Starts or stops processing the selected device's sound. The first time, Windows has to be
/// asked to let the audio part in.
pub fn turn_device(studio: &Entity<Studio>, is_on: bool, cx: &mut App) {
    let Some(device) = studio.read(cx).selected().cloned() else {
        return;
    };
    let route = &studio.read(cx).chain().route;
    let is_routed = route.to_virtual_mic && device.flow == Flow::Recording;
    if !is_on || is_routed || setup::state(&device.id) == State::Attached {
        studio.update(cx, |studio, cx| {
            studio.edit(cx, |chain| chain.enabled = is_on);
        });
        return;
    }
    let task = SetupTask::Attach(vec![device.id.clone()]);
    let studio = studio.clone();
    run_setup(task, cx, move |result, cx| {
        studio.update(cx, |studio, cx| match result {
            Ok(()) => {
                studio.select(&device.id, cx);
                studio.edit(cx, |chain| chain.enabled = true);
            }
            Err(Problem::Refused) => {}
            Err(Problem::Failed(reason)) => {
                studio.warn(format!("“{}” couldn't be set up. {reason}", device.name));
                cx.notify();
            }
        });
    });
}

/// Does a setup task without holding up the window.
pub fn run_setup(
    task: SetupTask,
    cx: &mut App,
    done: impl FnOnce(Result<(), Problem>, &mut App) + 'static,
) {
    let work = (cx.background_executor()).spawn(async move { setup::run_elevated(&task) });
    cx.spawn(async move |cx| {
        let result = work.await;
        cx.update(|cx| done(result, cx));
    })
    .detach();
}

/// False when there is no virtual cable to send the sound to.
pub fn use_virtual_mic(studio: &Entity<Studio>, is_on: bool, cx: &mut App) -> bool {
    if is_on && devices::cables(&studio.read(cx).devices).is_empty() {
        return false;
    }
    studio.update(cx, |studio, cx| {
        studio.edit(cx, |chain| chain.route.to_virtual_mic = is_on);
    });
    true
}

/// What apps call the microphone the sound is sent to.
pub fn virtual_mic_name(studio: &Studio) -> Option<String> {
    let cables = devices::cables(&studio.devices);
    let wanted = studio.chain().route.cable;
    let cable = match &wanted {
        Some(id) => cables.iter().find(|cable| cable.playback == *id),
        None => cables.first(),
    };
    Some(cable?.microphone_name.clone())
}

pub fn add_plugin(studio: &Entity<Studio>, found: FoundPlugin, cx: &mut App) {
    let plugin = Plugin {
        id: new_plugin_id(),
        name: found.name,
        vendor: found.vendor,
        format: found.format,
        path: found.path,
        class_id: found.class_id,
        enabled: true,
    };
    studio.update(cx, |studio, cx| studio.add_plugin(plugin, cx));
}

/// Random, so a new copy never picks up the settings of one that was removed.
fn new_plugin_id() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

pub fn add_plugin_folder(studio: &Entity<Studio>, library: &Entity<Library>, cx: &mut App) {
    let options = PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: None,
    };
    let (studio, library) = (studio.clone(), library.clone());
    let answer = cx.prompt_for_paths(options);
    ask(answer, cx, move |folders, cx| {
        studio.update(cx, |studio, cx| {
            studio.change_settings(cx, |settings| {
                for folder in folders {
                    if !settings.plugin_folders.contains(&folder) {
                        settings.plugin_folders.push(folder);
                    }
                }
            });
        });
        library.update(cx, |library, cx| library.refresh(true, cx));
    });
}

pub fn import_presets(studio: &Entity<Studio>, cx: &mut App) {
    let options = PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    };
    let studio = studio.clone();
    let answer = cx.prompt_for_paths(options);
    ask(answer, cx, move |files, cx| {
        studio.update(cx, |studio, cx| import_files(studio, &files, cx));
    });
}

pub fn import_files(studio: &mut Studio, files: &[PathBuf], cx: &mut Context<Studio>) {
    let mut names = Vec::new();
    for file in files {
        let shown = file.file_name().unwrap_or_default().to_string_lossy();
        match import::read(file) {
            Ok(imported) => {
                if !imported.left_out.is_empty() {
                    let left_out = imported.left_out.join(", ");
                    studio.warn(format!("“{shown}” was imported without: {left_out}"));
                }
                for preset in imported.presets {
                    names.push(preset.name.clone());
                    studio.add_preset(preset, cx);
                }
            }
            Err(reason) => studio.warn(format!("“{shown}” couldn't be imported. {reason}")),
        }
    }
    match names.as_slice() {
        [] => {}
        [name] => {
            studio.tell(format!("Imported “{name}”."));
            studio.apply_preset(name, cx);
        }
        _ => studio.tell(format!("Imported {} presets.", names.len())),
    }
    cx.notify();
}

fn ask(
    answer: oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>>,
    cx: &mut App,
    chosen: impl FnOnce(Vec<PathBuf>, &mut App) + 'static,
) {
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = answer.await {
            cx.update(|cx| chosen(paths, cx));
        }
    })
    .detach();
}

/// Shows up in the title bar once there is a new version.
pub fn update_button(cx: &App) -> Option<AnyElement> {
    Updates::of(cx).read(cx).button(cx)
}
