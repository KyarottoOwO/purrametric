use crate::Device;

/// A virtual cable: what is played into one end can be recorded from the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cable {
    /// The id of the end to play to.
    pub playback: String,
    /// The id of the end apps record from.
    pub recording: String,
    pub microphone_name: String,
}

pub fn cables(_devices: &[Device]) -> Vec<Cable> {
    Vec::new()
}
