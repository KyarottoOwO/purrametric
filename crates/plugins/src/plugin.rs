use std::mem::ManuallyDrop;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail, ensure};
use chain::PluginFormat;
use chain::message::FoundPlugin;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GWLP_HINSTANCE, GetAncestor, GetWindowLongPtrW,
};

use crate::MAX_STATE_BYTES;
use crate::audio::{PluginAudio, Started};
use crate::editor::{EditorWindow, View};
use crate::signals::{News, Signals};

/// What the formats have in common. Everything here is called on the thread that loaded it.
pub(crate) trait Format {
    /// Never called while something of the last start still exists.
    fn start(&mut self, sample_rate: f64, max_frames: usize) -> Result<Started>;
    fn save(&self) -> Result<Vec<u8>>;
    fn restore(&self, state: &[u8]) -> Result<()>;
    fn has_editor(&self) -> bool;
    fn view(&self) -> Result<Box<dyn View>>;
    fn addresses(&self) -> Range<usize>;
}

/// A loaded plugin. Every call can take as long as the plugin likes, and may crash.
pub struct Plugin {
    /// Before `format`, which it draws on.
    editor: Option<EditorWindow>,
    format: ManuallyDrop<Box<dyn Format>>,
    signals: Arc<Signals>,
    /// Held by us and by the current [`PluginAudio`].
    in_use: Arc<()>,
}

impl Plugin {
    /// Loads the plugin with this class id from a file, or its first one if the id is empty.
    /// `wake` is called from any thread when there is [`Plugin::news`]; it must not wait.
    pub fn load(
        path: &Path,
        format: PluginFormat,
        class_id: &str,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Plugin> {
        let signals = Arc::new(Signals::new(wake));
        let format: Box<dyn Format> = match format {
            PluginFormat::Vst3 => Box::new(crate::vst3::Vst3::load(path, class_id, &signals)?),
            #[cfg(feature = "vst2")]
            PluginFormat::Vst2 => Box::new(crate::vst2::Vst2::load(path, class_id, &signals)?),
            #[cfg(not(feature = "vst2"))]
            PluginFormat::Vst2 => bail!("This version of Purrametric can't use VST2 plugins."),
        };
        Ok(Plugin {
            editor: None,
            format: ManuallyDrop::new(format),
            signals,
            in_use: Arc::new(()),
        })
    }

    /// Starts the plugin, or starts it anew. The last [`PluginAudio`] must be gone.
    pub fn prepare(&mut self, sample_rate: f64, max_frames: usize) -> Result<PluginAudio> {
        ensure!(
            Arc::get_mut(&mut self.in_use).is_some(),
            "This plugin is still busy."
        );
        let started = self.format.start(sample_rate, max_frames)?;
        Ok(PluginAudio::new(started, self.in_use.clone()))
    }

    /// Everything the plugin wants to remember. Fine to call while it processes sound.
    pub fn save(&self) -> Result<Vec<u8>> {
        self.format.save()
    }

    /// Goes back to a saved state. Better not called while the plugin processes sound.
    pub fn restore(&self, state: &[u8]) -> Result<()> {
        ensure!(
            state.len() <= MAX_STATE_BYTES,
            "These settings are too big."
        );
        self.format.restore(state)
    }

    pub fn has_editor(&self) -> bool {
        self.format.has_editor()
    }

    /// Shows the plugin's window, or brings it to the front.
    pub fn open_editor(&mut self, title: &str) -> Result<()> {
        if let Some(editor) = &self.editor {
            editor.show();
            return Ok(());
        }
        if !self.has_editor() {
            bail!("This plugin has no window.");
        }
        let view = self.format.view()?;
        self.editor = Some(EditorWindow::open(title, view, self.signals.clone())?);
        Ok(())
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
    }

    pub fn is_editor_open(&self) -> bool {
        self.editor.is_some()
    }

    /// What happened since the last call.
    pub fn news(&self) -> News {
        self.signals.take()
    }

    /// Whether messages for this window end up in the plugin.
    pub fn owns_window(&self, window: HWND) -> bool {
        // SAFETY: plain calls, which also accept windows that are gone.
        let (root, module) = unsafe {
            (
                GetAncestor(window, GA_ROOT),
                GetWindowLongPtrW(window, GWLP_HINSTANCE) as usize,
            )
        };
        self.addresses().contains(&module)
            || (self.editor.as_ref()).is_some_and(|editor| editor.handle() == root)
    }

    /// Where the plugin's code is, to tell whose fault a crash is.
    pub fn addresses(&self) -> Range<usize> {
        self.format.addresses()
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.editor = None;
        // Unloading a plugin an audio thread can still call would be a crash; staying is a leak.
        if Arc::get_mut(&mut self.in_use).is_some() {
            // SAFETY: dropped once, here, and not used afterwards.
            unsafe { ManuallyDrop::drop(&mut self.format) };
        }
    }
}

/// Which plugins are in a file. Runs its code, so better in a process that may crash.
pub fn list(path: &Path, format: PluginFormat) -> Result<Vec<FoundPlugin>> {
    match format {
        PluginFormat::Vst3 => crate::vst3::list(path),
        #[cfg(feature = "vst2")]
        PluginFormat::Vst2 => crate::vst2::list(path),
        #[cfg(not(feature = "vst2"))]
        PluginFormat::Vst2 => bail!("This version of Purrametric can't use VST2 plugins."),
    }
}

/// A plugin's own name, or its file's if it has none.
pub(crate) fn name_or_file(name: String, path: &Path) -> String {
    if name.trim().is_empty() {
        let file = path.file_stem().unwrap_or(path.as_os_str());
        return file.to_string_lossy().into_owned();
    }
    name.trim().to_owned()
}
