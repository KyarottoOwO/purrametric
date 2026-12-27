use std::fmt;
use std::io;

const ERROR_VIRUS_INFECTED: i32 = 225;
const ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION: i32 = 4551;

/// Why there is no update. Shown to the user as it is.
#[derive(Debug)]
pub enum Problem {
    Offline(io::Error),
    /// GitHub answered with this HTTP status.
    Server(u32),
    /// Not signed by us, or changed after that.
    NotOurs,
    /// Made for a later version of this program.
    TooNew,
    NotForThisPc,
    /// The download isn't what the release says it is.
    Damaged,
    Disk(io::Error),
    Start(io::Error),
    /// The user said no to Windows' question.
    Declined,
    Setup(i32),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Offline(_) => write!(
                f,
                "GitHub can't be reached. Check your internet connection and try again."
            ),
            Problem::Server(status) => write!(
                f,
                "GitHub can't answer right now (code {status}). Try again later."
            ),
            Problem::NotOurs => write!(
                f,
                "This update isn't signed by Purrametric's makers, so it wasn't used."
            ),
            Problem::TooNew => write!(
                f,
                "The newest version can't be installed from here. Get it from the website."
            ),
            Problem::NotForThisPc => write!(
                f,
                "The newest version isn't available for this kind of PC yet."
            ),
            Problem::Damaged => write!(
                f,
                "The download didn't arrive in one piece, so it was deleted. Try again."
            ),
            Problem::Disk(error) => write!(f, "The download couldn't be saved: {error}"),
            Problem::Start(error) => match error.raw_os_error() {
                Some(ERROR_VIRUS_INFECTED | ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION) => write!(
                    f,
                    "Windows blocked the installer. Get the new version from the website instead."
                ),
                _ => write!(f, "The installer couldn't start: {error}"),
            },
            Problem::Declined => write!(
                f,
                "The update was cancelled, because it needs your permission in Windows."
            ),
            Problem::Setup(code) => write!(
                f,
                "The installer stopped (code {code}). Your version is still there."
            ),
        }
    }
}

impl std::error::Error for Problem {}
