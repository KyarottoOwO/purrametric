use std::io::{self, BufReader};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use chain::message::{FoundPlugin, ScanReport, read_line};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{prelude::*, *};

use crate::hosts::host_program;
use crate::studio::Studio;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The plugins on this PC, found by the plugin host so that a broken one can't take us down.
pub struct Library {
    studio: Entity<Studio>,
    pub plugins: Vec<FoundPlugin>,
    pub is_searching: bool,
}

impl Library {
    pub fn new(studio: Entity<Studio>) -> Library {
        Library {
            studio,
            plugins: Vec::new(),
            is_searching: false,
        }
    }

    /// Looks for plugins, once per run of the app unless `again` is set.
    pub fn refresh(&mut self, again: bool, cx: &mut Context<Self>) {
        #[cfg(feature = "demo")]
        return self.show(crate::demo::found_plugins());
        #[cfg(not(feature = "demo"))]
        self.look(again, cx);
    }

    #[cfg(not(feature = "demo"))]
    fn look(&mut self, again: bool, cx: &mut Context<Self>) {
        if self.is_searching || !(again || self.plugins.is_empty()) {
            return;
        }
        self.is_searching = true;
        cx.notify();
        let folders = self.studio.read(cx).settings.plugin_folders.clone();
        let (found, mut finds) = unbounded();
        let search = (cx.background_executor()).spawn(async move {
            search(&folders, again, &found).map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let mut plugins = Vec::new();
            while let Some(plugin) = finds.next().await {
                plugins.push(plugin);
                let shown = this.update(cx, |this, cx| {
                    if !again {
                        this.show(plugins.clone());
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = search.await;
            let _ = this.update(cx, |this, cx| {
                this.is_searching = false;
                this.show(plugins);
                if let Err(problem) = result {
                    this.studio.update(cx, |studio, cx| {
                        studio.warn(format!("Looking for plugins didn't work: {problem}"));
                        cx.notify();
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, mut plugins: Vec<FoundPlugin>) {
        plugins.sort_by_cached_key(|plugin| (plugin.name.to_lowercase(), plugin.format.name()));
        self.plugins = plugins;
    }
}

fn search(
    folders: &[PathBuf],
    again: bool,
    found: &UnboundedSender<FoundPlugin>,
) -> io::Result<()> {
    let mut command = Command::new(host_program()?);
    command.arg("scan");
    if again {
        command.arg("--again");
    }
    let mut child = command
        .args(folders)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut reports = BufReader::new(child.stdout.take().expect("stdout was asked for"));
    while let Some(report) = read_line(&mut reports) {
        if let ScanReport::Found(plugin) = report
            && found.unbounded_send(plugin).is_err()
        {
            child.kill()?;
        }
    }
    child.wait()?;
    Ok(())
}
