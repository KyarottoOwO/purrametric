//! Puts the audio part into Windows, attaches it to devices, and takes all of it out again.

use std::fmt;

/// How a device's sound is handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Detached,
    Attached,
    /// Windows or another program changed what was set up, so nothing is processed.
    Damaged,
}

/// Looks into the registry, which needs no special rights.
pub fn state(_device_id: &str) -> State {
    State::Detached
}

/// Something only an administrator may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Attach(Vec<String>),
    Detach(Vec<String>),
    /// Puts back whatever got lost on devices that should be attached.
    Repair,
    /// Detaches everything and removes the audio part from Windows.
    Uninstall,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The user said no to Windows' question.
    Refused,
    Failed(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Refused => write!(f, "Windows needs your permission for this."),
            Problem::Failed(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for Problem {}

/// Asks for permission, does the task in a process with administrator rights, and waits for it.
pub fn run_elevated(_task: &Task) -> Result<(), Problem> {
    Err(Problem::Failed("The audio part isn't there yet.".into()))
}
