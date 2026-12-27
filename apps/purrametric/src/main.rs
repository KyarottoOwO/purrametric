#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod assets;
mod autostart;
#[cfg(feature = "demo")]
mod demo;
mod hosts;
mod job;
mod library;
mod monitor;
mod studio;
mod theme;
mod tray;
mod ui;
mod updates;
mod win;

use anyhow::Result;
use gpui::QuitMode;

use crate::app::Start;
use crate::win::OnlyInstance;

fn main() -> Result<()> {
    #[cfg(feature = "demo")]
    demo::use_own_folders();
    let start = Start {
        in_tray: std::env::args().any(|argument| argument == "--tray"),
    };
    let Some(instance) = OnlyInstance::claim()? else {
        return Ok(());
    };
    gpui_platform::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            if let Err(problem) = app::start(start, instance, cx) {
                eprintln!("Purrametric couldn't start: {problem:#}");
                cx.quit();
            }
        });
    Ok(())
}
