use std::io::{self, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chain::message::{FoundPlugin, ScanReport, read_line};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{prelude::*, *};

use crate::hosts::host_program;
use crate::studio::Studio;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MOST_REASONS: usize = 3;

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
        let (reported, mut reports) = unbounded();
        let search = (cx.background_executor()).spawn(async move {
            search(&folders, again, &reported).map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let mut plugins = Vec::new();
            let mut skipped = Vec::new();
            while let Some(report) = reports.next().await {
                match report {
                    ScanReport::Found(plugin) => plugins.push(plugin),
                    ScanReport::Skipped { path, reason } => {
                        skipped.push((path, reason));
                        continue;
                    }
                }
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
                if again && !skipped.is_empty() {
                    this.studio.update(cx, |studio, cx| {
                        studio.warn(describe(&skipped));
                        cx.notify();
                    });
                }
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

/// Tells the user why plugins they may be looking for aren't in the list.
fn describe(skipped: &[(PathBuf, String)]) -> String {
    let mut text = match skipped.len() {
        1 => "One plugin can't be used.".to_owned(),
        count => format!("{count} plugins can't be used."),
    };
    for (path, reason) in skipped.iter().take(MOST_REASONS) {
        let name = path.file_name().map(Path::new).unwrap_or(path);
        text.push_str(&format!("\n{}: {reason}", name.display()));
    }
    let untold = skipped.len().saturating_sub(MOST_REASONS);
    if untold > 0 {
        text.push_str(&format!("\nAnd {untold} more."));
    }
    text
}

fn search(
    folders: &[PathBuf],
    again: bool,
    reported: &UnboundedSender<ScanReport>,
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
        if reported.unbounded_send(report).is_err() {
            child.kill()?;
        }
    }
    child.wait()?;
    Ok(())
}
