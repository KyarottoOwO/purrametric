//! Takes a microphone's sound somewhere else: to a virtual microphone, or to the user's ears.

use std::io;

use chain::message::Routing;

use crate::rack::RackAudio;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// Does the whole chain and plays the result into a virtual cable: the one with this playback
    /// id, or the first one there is.
    FeedCable {
        cable: Option<String>,
        monitor: bool,
    },
    /// Plays what comes from the microphone on the default output, so people can hear
    /// themselves. The audio engine has done the rest already.
    Monitor,
}

/// Runs until it is dropped.
pub struct Router {}

impl Router {
    pub fn start(
        _microphone: &str,
        _job: Job,
        _plugins: RackAudio,
        _report: impl Fn(Routing) + Send + 'static,
    ) -> io::Result<Router> {
        Ok(Router {})
    }
}
