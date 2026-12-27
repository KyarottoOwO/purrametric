use windows::Win32::Media::Audio::{
    AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{Interface, Result};

use crate::list::find;

/// Whether another process is playing to or recording from this device right now.
pub fn is_used_by_others(device_id: &str) -> Result<bool> {
    let own = std::process::id();
    // SAFETY: COM calls on interfaces that live through them.
    unsafe {
        let manager: IAudioSessionManager2 = find(device_id)?.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for index in 0..sessions.GetCount()? {
            let session = sessions.GetSession(index)?;
            if session.GetState()? != AudioSessionStateActive {
                continue;
            }
            let control: IAudioSessionControl2 = session.cast()?;
            if control.GetProcessId().unwrap_or_default() != own {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
