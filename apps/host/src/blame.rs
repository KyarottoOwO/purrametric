//! Finds out which plugin is to blame when this process crashes or hangs, says so, and ends it.

use std::cell::Cell;
use std::ops::Range;
use std::ptr;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize};
use std::thread;
use std::time::Duration;

use chain::message::Report;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, RtlCaptureStackBackTrace, SetUnhandledExceptionFilter,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_MESSAGE, PostMessageW, RegisterClassW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WNDCLASSW,
};
use windows::core::w;

use crate::pipe;

const CRASHED: u32 = 70;
const HUNG: u32 = 71;

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A block that takes longer than this many looks never ends.
const PATIENCE_WITH_SOUND: u32 = 3;
/// Loading and opening plugins can take long on a busy PC. Dialogs don't count, they keep
/// answering messages.
const PATIENCE_WITH_WINDOW: u32 = 20;

/// A plugin that could take this process down. Lives until the end, since a crash can look at it
/// at any time; that costs a few hundred bytes for each time a plugin is loaded.
pub struct Suspect {
    /// The report, made in advance: there may be no memory left to make it with.
    last_words: Vec<u8>,
    /// Where the plugin's code is, while it is loaded.
    code_start: AtomicUsize,
    code_end: AtomicUsize,
    older: Option<&'static Suspect>,
}

static NEWEST: AtomicPtr<Suspect> = AtomicPtr::new(ptr::null_mut());

/// What the thread for windows or the one for sound is doing.
struct Duty {
    running: AtomicPtr<Suspect>,
    /// Changes with every start and end of a call into a plugin.
    steps: AtomicU64,
}

static WINDOW: Duty = Duty::new();
static SOUND: Duty = Duty::new();

thread_local! {
    static DUTY: Cell<&'static Duty> = const { Cell::new(&SOUND) };
    static RUNNING: Cell<Option<&'static Suspect>> = const { Cell::new(None) };
}

impl Duty {
    const fn new() -> Duty {
        Duty {
            running: AtomicPtr::new(ptr::null_mut()),
            steps: AtomicU64::new(0),
        }
    }

    fn running(&self) -> Option<&'static Suspect> {
        // SAFETY: null or a suspect, and those are never freed.
        unsafe { self.running.load(Acquire).as_ref() }
    }

    fn switch_to(&self, suspect: Option<&'static Suspect>) {
        RUNNING.set(suspect);
        let pointer = suspect.map_or(ptr::null_mut(), |it| ptr::from_ref(it).cast_mut());
        self.running.store(pointer, Release);
        self.steps.fetch_add(1, Relaxed);
    }
}

impl Suspect {
    /// Only the thread for windows makes these.
    pub fn new(plugin: &str) -> &'static Suspect {
        let last_words = pipe::line(&Report::PluginCrashed {
            plugin: plugin.to_owned(),
        });
        // SAFETY: null or a suspect, and those are never freed.
        let older = unsafe { NEWEST.load(Acquire).as_ref() };
        let suspect: &'static Suspect = Box::leak(Box::new(Suspect {
            last_words,
            code_start: AtomicUsize::new(0),
            code_end: AtomicUsize::new(0),
            older,
        }));
        NEWEST.store(ptr::from_ref(suspect).cast_mut(), Release);
        suspect
    }

    pub fn set_code(&self, addresses: Range<usize>) {
        self.code_start.store(addresses.start, Relaxed);
        self.code_end.store(addresses.end, Relaxed);
    }

    /// Everything that calls into the plugin goes through here.
    pub fn run<T>(&'static self, work: impl FnOnce() -> T) -> T {
        let duty = DUTY.get();
        let before = RUNNING.get();
        duty.switch_to(Some(self));
        let result = work();
        duty.switch_to(before);
        result
    }

    fn holds(&self, address: usize) -> bool {
        (self.code_start.load(Relaxed)..self.code_end.load(Relaxed)).contains(&address)
    }
}

fn suspects() -> impl Iterator<Item = &'static Suspect> {
    // SAFETY: null or a suspect, and those are never freed.
    let newest = unsafe { NEWEST.load(Acquire).as_ref() };
    std::iter::successors(newest, |suspect| suspect.older)
}

/// Ends the process in case of a crash, without the usual message from Windows. Some plugins put
/// something else in place while they load, so this is called again after that.
pub fn catch_crashes() {
    // SAFETY: the function is right for this and stays there.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows passes a valid structure, or null in odd cases.
    let address = unsafe {
        (info.as_ref())
            .and_then(|info| info.ExceptionRecord.as_ref())
            .map_or(0, |record| record.ExceptionAddress as usize)
    };
    end(find_culprit(address), CRASHED)
}

/// Threads a plugin started itself are told by the code they were running.
fn find_culprit(crash_address: usize) -> Option<&'static Suspect> {
    if let Some(suspect) = RUNNING.get() {
        return Some(suspect);
    }
    let mut callers = [ptr::null_mut(); 62];
    // SAFETY: only reads this thread's stack.
    let count = unsafe { RtlCaptureStackBackTrace(0, &mut callers, None) };
    let callers = callers[..count.into()]
        .iter()
        .map(|caller| *caller as usize);
    std::iter::once(crash_address)
        .chain(callers)
        .find_map(|address| suspects().find(|suspect| suspect.holds(address)))
        .or_else(|| SOUND.running())
        .or_else(|| WINDOW.running())
}

fn end(culprit: Option<&Suspect>, code: u32) -> ! {
    if let Some(suspect) = culprit {
        let _ = pipe::send_line(&suspect.last_words);
    }
    terminate(code)
}

/// Ends the process at once, without running anything of the plugins.
pub fn terminate(code: u32) -> ! {
    loop {
        // SAFETY: ends this process, so nothing can go wrong afterwards.
        let _ = unsafe { TerminateProcess(GetCurrentProcess(), code) };
    }
}

const BEAT: u32 = WM_APP;
static BEATS_ANSWERED: AtomicU64 = AtomicU64::new(0);

/// Watches this thread, which has to be the one for windows, and the one for sound.
pub fn watch_for_hangs() -> windows::core::Result<()> {
    DUTY.set(&WINDOW);
    let window = beat_window()?.0 as usize;
    thread::Builder::new()
        .name("hang watch".into())
        .spawn(move || watch(HWND(window as *mut _)))?;
    Ok(())
}

fn watch(window: HWND) {
    let mut sound_steps = 0;
    let mut window_steps = 0;
    let mut beats_sent = 0;
    let (mut sound_waits, mut window_waits) = (0, 0);
    loop {
        // Looks are counted instead of time, so that a PC waking up from sleep isn't a hang.
        thread::sleep(LOOK_EVERY);
        let steps = SOUND.steps.load(Relaxed);
        let is_stuck = SOUND.running().is_some() && steps == sound_steps;
        sound_steps = steps;
        sound_waits = if is_stuck { sound_waits + 1 } else { 0 };
        if sound_waits >= PATIENCE_WITH_SOUND {
            end(SOUND.running(), HUNG);
        }

        let steps = WINDOW.steps.load(Relaxed);
        let has_answered = BEATS_ANSWERED.load(Relaxed) == beats_sent;
        if has_answered {
            // SAFETY: the window exists for as long as the process.
            if unsafe { PostMessageW(Some(window), BEAT, WPARAM(0), LPARAM(0)) }.is_ok() {
                beats_sent += 1;
            }
        }
        let is_stuck = !has_answered && steps == window_steps;
        window_steps = steps;
        window_waits = if is_stuck { window_waits + 1 } else { 0 };
        if window_waits >= PATIENCE_WITH_WINDOW {
            end(WINDOW.running(), HUNG);
        }
    }
}

/// An invisible window, because only those get their messages while a menu or dialog is open.
fn beat_window() -> windows::core::Result<HWND> {
    // SAFETY: the class has a procedure of the right type, and the window needs no data.
    unsafe {
        let class = w!("PurrametricBeat");
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(answer_beat),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let (extended, style) = (WINDOW_EX_STYLE::default(), WINDOW_STYLE::default());
        let parent = Some(HWND_MESSAGE);
        CreateWindowExW(
            extended,
            class,
            None,
            style,
            0,
            0,
            0,
            0,
            parent,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe extern "system" fn answer_beat(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == BEAT {
        BEATS_ANSWERED.fetch_add(1, Relaxed);
        return LRESULT(0);
    }
    // SAFETY: passes on exactly what came in.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
