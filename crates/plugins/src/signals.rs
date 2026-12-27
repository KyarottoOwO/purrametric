use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{AcqRel, Release};

/// What a plugin told us since the last time somebody asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct News {
    /// Its settings may have changed.
    pub is_edited: bool,
    /// Its latency or channels changed, which takes a new [`crate::Plugin::prepare`].
    pub needs_restart: bool,
    /// The user closed the editor window.
    pub wants_editor_closed: bool,
}

/// Collects news from any thread, even in the middle of calls into the plugin.
pub(crate) struct Signals {
    is_edited: AtomicBool,
    needs_restart: AtomicBool,
    wants_editor_closed: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Signals {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Signals {
        Signals {
            is_edited: AtomicBool::new(false),
            needs_restart: AtomicBool::new(false),
            wants_editor_closed: AtomicBool::new(false),
            wake: Box::new(wake),
        }
    }

    pub fn edited(&self) {
        self.raise(&self.is_edited);
    }

    pub fn needs_restart(&self) {
        self.raise(&self.needs_restart);
    }

    pub fn close_editor(&self) {
        self.raise(&self.wants_editor_closed);
    }

    pub fn take(&self) -> News {
        News {
            is_edited: self.is_edited.swap(false, AcqRel),
            needs_restart: self.needs_restart.swap(false, AcqRel),
            wants_editor_closed: self.wants_editor_closed.swap(false, AcqRel),
        }
    }

    fn raise(&self, flag: &AtomicBool) {
        if !flag.swap(true, Release) {
            (self.wake)();
        }
    }
}
