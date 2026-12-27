use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl,
};
use windows::core::{PCWSTR, Result, implement};

use crate::list::enumerator;

/// Calls back, on a thread of Windows, when devices come, go or change places as the default.
pub struct Watch {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl Watch {
    pub fn start(changed: impl Fn() + Send + Sync + 'static) -> Result<Watch> {
        let enumerator = enumerator()?;
        let client: IMMNotificationClient = Client {
            changed: Box::new(changed),
        }
        .into();
        // SAFETY: the client is kept alive until it is unregistered on drop.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
        Ok(Watch { enumerator, client })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: registered in `start` with this same client.
        let _ = unsafe { (self.enumerator).UnregisterEndpointNotificationCallback(&self.client) };
    }
}

#[implement(IMMNotificationClient)]
struct Client {
    changed: Box<dyn Fn() + Send + Sync>,
}

impl IMMNotificationClient_Impl for Client_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        (self.changed)();
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        (self.changed)();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        (self.changed)();
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        (self.changed)();
        Ok(())
    }

    /// Volume and level changes come through here many times a second; none of them matter.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
