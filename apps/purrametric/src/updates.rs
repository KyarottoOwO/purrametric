use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use gpui::{prelude::*, *};
use update::Release;

use crate::app::AppEvent;
use crate::studio::Studio;
use crate::theme::palette;
use crate::ui::widgets::{Look, button, icon, tip};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Nothing new, as far as anyone looked.
    Current,
    Checking,
    Available(Release),
    Downloading(f32),
    Ready(PathBuf),
    Failed(String),
}

pub struct Updates {
    pub state: UpdateState,
    studio: Entity<Studio>,
    events: futures::channel::mpsc::UnboundedSender<AppEvent>,
}

struct Shared(Entity<Updates>);

impl Global for Shared {}

impl Updates {
    /// Starts looking for new versions from time to time, if that is wanted.
    pub fn start(
        studio: Entity<Studio>,
        events: futures::channel::mpsc::UnboundedSender<AppEvent>,
        cx: &mut App,
    ) -> Entity<Updates> {
        let updates = cx.new(|cx: &mut Context<Updates>| {
            cx.spawn(async move |this, cx| {
                let mut wait = FIRST_CHECK_AFTER;
                loop {
                    cx.background_executor().timer(wait).await;
                    wait = CHECK_EVERY;
                    let checked = this.update(cx, |this, cx| {
                        if this.studio.read(cx).settings.check_for_updates {
                            this.check(false, cx);
                        }
                    });
                    if checked.is_err() {
                        return;
                    }
                }
            })
            .detach();
            Updates {
                state: UpdateState::Current,
                studio,
                events,
            }
        });
        cx.set_global(Shared(updates.clone()));
        updates
    }

    pub fn of(cx: &App) -> Entity<Updates> {
        cx.global::<Shared>().0.clone()
    }

    /// `is_asked` tells whether somebody waits for the answer, so failing matters.
    pub fn check(&mut self, is_asked: bool, cx: &mut Context<Self>) {
        let is_busy = matches!(
            self.state,
            UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Ready(_)
        );
        if is_busy {
            return;
        }
        if is_asked {
            self.state = UpdateState::Checking;
            cx.notify();
        }
        let work = (cx.background_executor()).spawn(async { update::check(VERSION) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(release)) => this.state = UpdateState::Available(release),
                    Ok(None) if is_asked => this.state = UpdateState::Current,
                    Err(problem) if is_asked => this.state = UpdateState::Failed(problem),
                    Ok(None) | Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn download(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(release) = &self.state else {
            return;
        };
        let release = release.clone();
        self.state = UpdateState::Downloading(0.0);
        cx.notify();
        let progress = Arc::new(AtomicU32::new(0));
        let work = cx.background_executor().spawn({
            let progress = progress.clone();
            async move {
                update::download(&release, |part| {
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
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(installer) => UpdateState::Ready(installer),
                    Err(problem) => UpdateState::Failed(problem),
                };
                this.install(cx);
            });
        })
        .detach();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        if let UpdateState::Ready(installer) = &self.state {
            match update::install(installer) {
                Ok(()) => {
                    let _ = self.events.unbounded_send(AppEvent::Quit);
                }
                Err(problem) => self.state = UpdateState::Failed(problem),
            }
        }
        cx.notify();
    }

    pub fn button(&self, cx: &App) -> Option<AnyElement> {
        let (text, hint) = match &self.state {
            UpdateState::Available(release) => (
                format!("Update to {}", release.version),
                "Downloads it, then restarts Purrametric",
            ),
            UpdateState::Downloading(part) => (
                format!("Downloading, {:.0}%", part * 100.0),
                "Purrametric restarts when it's done",
            ),
            _ => return None,
        };
        Some(
            button("update", Look::Accent, cx)
                .h(px(26.0))
                .tooltip(tip(hint))
                .on_click(|_, _, cx| {
                    Updates::of(cx).update(cx, |updates, cx| updates.download(cx));
                })
                .child(icon("download", 14.0, palette(cx).on_accent))
                .child(text)
                .into_any_element(),
        )
    }
}
