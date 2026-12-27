/// A virtual cable: what is played into one end can be recorded from the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cable {
    /// The id of the end to play to.
    pub playback: String,
    /// The id of the end apps record from.
    pub recording: String,
    /// What apps call that end.
    pub microphone_name: String,
}

/// The virtual cables on this PC. Takes a moment, so keep it off the window's thread.
pub fn cables() -> windows::core::Result<Vec<Cable>> {
    Ok(Vec::new())
}
