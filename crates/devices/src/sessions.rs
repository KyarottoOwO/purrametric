use std::collections::HashMap;
use std::sync::Arc;

use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{BOOL, GUID, Interface, PCWSTR, Ref, Result, implement};

use crate::list::{find, take_text};

/// Whether another process is playing to or recording from this device right now.
pub fn is_used_by_others(device_id: &str) -> Result<bool> {
    // SAFETY: a COM call on an interface that lives through it.
    let manager: IAudioSessionManager2 = unsafe { find(device_id)?.Activate(CLSCTX_ALL, None)? };
    Ok(sessions_of_others(&manager)?.iter().any(is_active))
}

fn sessions_of_others(manager: &IAudioSessionManager2) -> Result<Vec<IAudioSessionControl2>> {
    let own = std::process::id();
    let mut others = Vec::new();
    // SAFETY: COM calls on interfaces that live through them.
    unsafe {
        let sessions = manager.GetSessionEnumerator()?;
        for index in 0..sessions.GetCount()? {
            let session: IAudioSessionControl2 = sessions.GetSession(index)?.cast()?;
            if session.GetProcessId().unwrap_or_default() != own {
                others.push(session);
            }
        }
    }
    Ok(others)
}

fn is_active(session: &IAudioSessionControl2) -> bool {
    // SAFETY: a COM call on a live interface.
    unsafe { session.GetState() }.is_ok_and(|state| state == AudioSessionStateActive)
}

type Changed = Arc<dyn Fn() + Send + Sync>;

/// Calls back, on a thread of Windows, when other processes may have started or stopped using a
/// device. [`Users::are_there`] then tells whether one does.
pub struct Users {
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    changed: Changed,
    watched: HashMap<String, WatchedSession>,
}

impl Users {
    pub fn watch(device_id: &str, changed: impl Fn() + Send + Sync + 'static) -> Result<Users> {
        let changed: Changed = Arc::new(changed);
        let created: IAudioSessionNotification = SessionCreated(changed.clone()).into();
        // SAFETY: the notification is kept alive until it is unregistered on drop.
        let manager: IAudioSessionManager2 = unsafe {
            let manager: IAudioSessionManager2 = find(device_id)?.Activate(CLSCTX_ALL, None)?;
            manager.RegisterSessionNotification(&created)?;
            manager
        };
        Ok(Users {
            manager,
            created,
            changed,
            watched: HashMap::new(),
        })
    }

    /// Has to be called once before Windows tells about anything new.
    pub fn are_there(&mut self) -> Result<bool> {
        let mut still_there = HashMap::new();
        let mut is_used = false;
        for session in sessions_of_others(&self.manager)? {
            // SAFETY: the text comes from the COM allocator.
            let id = unsafe { take_text(session.GetSessionInstanceIdentifier()?) };
            let watched = match self.watched.remove(&id) {
                Some(watched) => watched,
                None => WatchedSession::start(&session, self.changed.clone())?,
            };
            // Asked after watching started, so that no change falls in between.
            is_used |= is_active(&session);
            still_there.insert(id, watched);
        }
        self.watched = still_there;
        Ok(is_used)
    }
}

impl Drop for Users {
    fn drop(&mut self) {
        // SAFETY: registered in `watch` with this same object.
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.created) };
    }
}

struct WatchedSession {
    session: IAudioSessionControl2,
    events: IAudioSessionEvents,
}

impl WatchedSession {
    fn start(session: &IAudioSessionControl2, changed: Changed) -> Result<WatchedSession> {
        let events: IAudioSessionEvents = SessionEvents(changed).into();
        // SAFETY: the object is kept alive until it is unregistered on drop.
        unsafe { session.RegisterAudioSessionNotification(&events)? };
        Ok(WatchedSession {
            session: session.clone(),
            events,
        })
    }
}

impl Drop for WatchedSession {
    fn drop(&mut self) {
        // SAFETY: registered in `start` with this same object.
        let _ = unsafe { (self.session).UnregisterAudioSessionNotification(&self.events) };
    }
}

#[implement(IAudioSessionNotification)]
struct SessionCreated(Changed);

impl IAudioSessionNotification_Impl for SessionCreated_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        (self.0)();
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct SessionEvents(Changed);

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        (self.0)();
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        (self.0)();
        Ok(())
    }

    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}
