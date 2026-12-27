use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use chain::store;
use futures::channel::mpsc::UnboundedSender;
use gpui::{prelude::*, *};
use update::{History, Installer, Release, RunningMarker, Version};

use crate::app::AppEvent;
use crate::studio::Studio;
use crate::theme::palette;
use crate::ui::keyboard::Walk;
use crate::ui::notes::notes;
use crate::ui::widgets::{Hang, Look, button, icon, popover, tip};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

const FIRST_LOOK_AFTER: Duration = Duration::from_secs(20);
/// How often to see whether a check is due. Short, because the PC may have slept in between.
const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

const PANEL_WIDTH: f32 = 380.0;
const LONGEST_NOTES: f32 = 340.0;

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Nothing new, as far as anyone looked.
    Current,
    Checking,
    Available(Release),
    Downloading(f32),
    /// Setup runs and waits for the user's permission. After that it ends the app.
    Ready(Version),
    Failed(String),
}

/// Also the button in the title bar, and what hangs from it.
pub struct Updates {
    pub state: UpdateState,
    /// The last one the user wanted, to try again.
    wanted: Option<Release>,
    /// What changed with the last update, until the user has seen it.
    news: Option<String>,
    is_open: bool,
    walk: Rc<Walk>,
    focus_before: Option<FocusHandle>,
    history: History,
    studio: Entity<Studio>,
}

struct Shared(Entity<Updates>);

impl Global for Shared {}

impl Updates {
    /// Starts looking for new versions from time to time, if that is wanted.
    pub fn start(
        studio: Entity<Studio>,
        events: UnboundedSender<AppEvent>,
        cx: &mut App,
    ) -> Entity<Updates> {
        quit_for_setup(events);
        cx.background_executor()
            .spawn(async { update::clear_downloads(&downloads_folder()) })
            .detach();
        let updates = cx.new(|cx: &mut Context<Updates>| {
            cx.spawn(async move |this, cx| {
                let mut wait = FIRST_LOOK_AFTER;
                loop {
                    cx.background_executor().timer(wait).await;
                    wait = LOOK_EVERY;
                    if this.update(cx, Self::check_if_due).is_err() {
                        return;
                    }
                }
            })
            .detach();
            let mut updates = Updates {
                state: UpdateState::Current,
                wanted: None,
                news: None,
                is_open: false,
                walk: Rc::new(Walk::new(cx)),
                focus_before: None,
                history: History::load(&history_file()),
                studio,
            };
            updates.look_for_news();
            updates
        });
        cx.set_global(Shared(updates.clone()));
        updates
    }

    pub fn of(cx: &App) -> Entity<Updates> {
        cx.global::<Shared>().0.clone()
    }

    fn look_for_news(&mut self) {
        let news = match &self.history.news_shown {
            Some(seen) => update::news(CHANGELOG, seen, &version()),
            None => String::new(),
        };
        if news.is_empty() {
            self.news_were_shown();
        } else {
            self.news = Some(news);
            self.is_open = true;
        }
    }

    fn news_were_shown(&mut self) {
        let current = Some(version());
        if self.history.news_shown != current {
            self.history.news_shown = current;
            self.remember();
        }
    }

    fn remember(&self) {
        if let Err(problem) = self.history.save(&history_file()) {
            eprintln!("The time of the last update check couldn't be saved: {problem}");
        }
    }

    fn check_if_due(&mut self, cx: &mut Context<Self>) {
        let is_wanted = self.studio.read(cx).settings.check_for_updates;
        if is_wanted && self.history.is_check_due(CHECK_EVERY) {
            self.check(false, cx);
        }
    }

    fn is_updating(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Downloading(_) | UpdateState::Ready(_)
        )
    }

    /// `is_asked` tells whether somebody waits for the answer, so failing matters.
    pub fn check(&mut self, is_asked: bool, cx: &mut Context<Self>) {
        if self.is_updating() || self.state == UpdateState::Checking {
            return;
        }
        if is_asked {
            self.state = UpdateState::Checking;
            cx.notify();
        }
        let work = (cx.background_executor()).spawn(async { update::check(&version()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let was_answered = !matches!(result, Err(update::Problem::Offline(_)));
                if was_answered {
                    this.history.has_checked();
                    this.remember();
                }
                // Somebody may have started an update they knew of already.
                if this.is_updating() {
                    return;
                }
                match result {
                    Ok(Some(release)) => this.state = UpdateState::Available(release),
                    Ok(None) if is_asked => this.state = UpdateState::Current,
                    Err(problem) if is_asked => {
                        this.wanted = None;
                        this.state = UpdateState::Failed(problem.to_string());
                    }
                    Ok(None) | Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn download(&mut self, release: Release, window: &mut Window, cx: &mut Context<Self>) {
        self.hide(window, cx);
        self.wanted = Some(release.clone());
        self.state = UpdateState::Downloading(0.0);
        cx.notify();
        let new_version = release.version.clone();
        let progress = Arc::new(AtomicU32::new(0));
        let work = cx.background_executor().spawn({
            let progress = progress.clone();
            async move {
                update::download(&release, &downloads_folder(), |part| {
                    progress.store(part.to_bits(), Ordering::Relaxed);
                })
            }
        });
        let shown = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_EVERY).await;
                let part = f32::from_bits(progress.load(Ordering::Relaxed));
                let _ = this.update(cx, |this: &mut Updates, cx| {
                    this.state = UpdateState::Downloading(part);
                    cx.notify();
                });
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            drop(shown);
            let _ = this.update(cx, |this, cx| match result {
                Ok(installer) => this.install(installer, new_version, cx),
                Err(problem) => this.fail(&problem, cx),
            });
        })
        .detach();
    }

    fn install(&mut self, installer: Installer, new_version: Version, cx: &mut Context<Self>) {
        self.state = UpdateState::Ready(new_version);
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { installer.start()?.wait() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.state = UpdateState::Current;
                    cx.notify();
                }
                Err(problem) => this.fail(&problem, cx),
            });
        })
        .detach();
    }

    fn fail(&mut self, problem: &update::Problem, cx: &mut Context<Self>) {
        self.state = UpdateState::Failed(problem.to_string());
        self.is_open = true;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide(window, cx);
        self.news = None;
        cx.notify();
    }

    fn hide(&mut self, window: &mut Window, cx: &mut App) {
        self.is_open = false;
        if let Some(focus) = self.focus_before.take() {
            window.focus(&focus, cx);
        }
    }

    fn title_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let p = palette(cx);
        let quiet = |text: String, hint: &'static str| {
            button("update", Look::Raised, cx)
                .cursor_default()
                .tooltip(tip(hint))
                .child(text)
        };
        let shown = match &self.state {
            UpdateState::Available(release) => button("update", Look::Accent, cx)
                .child(icon("download", 14.0, p.on_accent))
                .child(format!("Update to {}", release.version)),
            UpdateState::Downloading(part) => quiet(
                format!("Downloading, {:.0}%", part * 100.0),
                "Purrametric restarts when it's done",
            ),
            UpdateState::Ready(_) => quiet(
                "Installing…".into(),
                "Say yes when Windows asks for your permission",
            ),
            UpdateState::Failed(_) if self.wanted.is_some() => button("update", Look::Raised, cx)
                .child(icon("warning", 14.0, p.warning))
                .child("Update failed"),
            _ if self.news.is_some() => button("update", Look::Raised, cx).child("What's new"),
            _ => return None,
        };
        Some(shown.h(px(26.0)).when(!self.is_updating(), |button| {
            button.on_click(cx.listener(|this, _, window, cx| {
                this.is_open = true;
                this.focus_before = window.focused(cx);
                window.focus(&this.walk.panel, cx);
                cx.notify();
            }))
        }))
    }

    fn panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let panel = match (&self.state, &self.wanted, &self.news) {
            (UpdateState::Available(release), ..) => self.offer(release, cx),
            (UpdateState::Failed(problem), Some(release), _) => self.apology(problem, release, cx),
            (UpdateState::Downloading(_) | UpdateState::Ready(_), ..) => return None,
            (_, _, Some(news)) => self.whats_new(news, cx),
            _ => return None,
        };
        Some(panel)
    }

    fn offer(&self, release: &Release, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let wanted = release.clone();
        panel(format!("Purrametric {}", release.version))
            .child(scrolling(notes(&release.notes, &p)))
            .child(div().text_size(px(12.0)).text_color(p.muted).child(
                "Windows asks for your permission. Then Purrametric restarts, and the sound may \
                 stop for a moment.",
            ))
            .child(
                answers()
                    .child(self.close_button("Later", cx))
                    .child(self.download_button("Update now", wanted, cx)),
            )
    }

    fn apology(&self, problem: &str, release: &Release, cx: &mut Context<Self>) -> Div {
        let page = update::page(&release.version);
        panel(format!("Purrametric is still {VERSION}"))
            .child(problem.to_owned())
            .child(
                answers()
                    .child(
                        button("website", Look::Plain, cx)
                            .on_click(move |_, _, cx| cx.open_url(&page))
                            .child("Website"),
                    )
                    .child(self.download_button("Try again", release.clone(), cx)),
            )
    }

    fn whats_new(&self, news: &str, cx: &mut Context<Self>) -> Div {
        panel(format!("New in {VERSION}"))
            .child(scrolling(notes(news, &palette(cx))))
            .child(answers().child(self.close_button("Close", cx)))
    }

    fn close_button(&self, text: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        button("close", Look::Plain, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(text)
    }

    fn download_button(
        &self,
        text: &'static str,
        release: Release,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button("download", Look::Accent, cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.download(release.clone(), window, cx);
            }))
            .child(text)
    }
}

impl Render for Updates {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = if self.is_open { self.panel(cx) } else { None };
        if panel.is_some() && self.news.is_some() {
            self.news_were_shown();
        }
        let this = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close(window, cx));
        };
        div()
            .relative()
            .children(self.title_button(cx))
            .children(panel.map(|panel| popover(Hang::Right, panel, &self.walk, window, cx, close)))
    }
}

fn panel(title: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w(px(PANEL_WIDTH))
        .p(px(16.0))
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn scrolling(content: Div) -> Stateful<Div> {
    div()
        .id("notes")
        .max_h(px(LONGEST_NOTES))
        .overflow_y_scroll()
        .child(content)
}

fn answers() -> Div {
    div().flex().justify_end().gap(px(8.0))
}

fn version() -> Version {
    VERSION.parse().expect("cargo accepts nothing else")
}

fn history_file() -> PathBuf {
    store::user_folder().join("updates.json")
}

/// Installers are large and belong to this PC, so they stay out of the folder with the settings.
fn downloads_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Purrametric")
        .join("updates")
}

/// Without this Setup still works, but it has to end the app the hard way.
fn quit_for_setup(events: UnboundedSender<AppEvent>) {
    let watching = RunningMarker::new().and_then(|marker| {
        std::thread::Builder::new()
            .name("setup".into())
            .spawn(move || {
                marker.wait_for_setup();
                let _ = events.unbounded_send(AppEvent::Quit);
                // Setup takes this mark as "still running", so it stays until the process ends.
                std::mem::forget(marker);
            })
    });
    if let Err(problem) = watching {
        eprintln!("Setup won't be able to end the app: {problem}");
    }
}
