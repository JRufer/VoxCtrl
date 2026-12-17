//! What gets spoken, and the callbacks around speaking it. Shared by the
//! playback worker and by synthesis without playback (the server).

use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Utterance {
    pub text: String,
    pub voice: Option<String>,
    pub source_label: Option<String>,
}

pub type PlaybackCallback = Arc<dyn Fn() + Send + Sync + 'static>;
/// Called as an engine's audio starts playing, with how long it will play
/// for at the current speed. `None` from engines that stream, which don't
/// know until they've finished (Phonon, Inflect, eSpeak).
pub type PlaybackStartCallback = Arc<dyn Fn(Option<Duration>) + Send + Sync + 'static>;
/// Called when an utterance starts playing, with the utterance as it was
/// queued (before snippet expansion and vocabulary fixes, which only shape
/// how it is pronounced) and how long it will play for, when known.
pub type UtteranceCallback = Arc<dyn Fn(&Utterance, Option<Duration>) + Send + Sync + 'static>;

/// How long audio that lasts `length` at normal speed plays for at `speed`.
pub fn playing_time(length: Duration, speed: f32) -> Duration {
    if speed > 0.0 && speed.is_finite() {
        length.div_f32(speed)
    } else {
        length
    }
}

/// Called with a human-readable message whenever an utterance fails to play
/// (engine missing, voice not downloaded, audio device unavailable, ...).
pub type ErrorCallback = Arc<dyn Fn(String) + Send + Sync + 'static>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_time_follows_the_speed() {
        assert_eq!(playing_time(Duration::from_secs(3), 1.0), Duration::from_secs(3));
        assert_eq!(playing_time(Duration::from_secs(3), 2.0), Duration::from_millis(1500));
        assert_eq!(playing_time(Duration::from_secs(3), 0.5), Duration::from_secs(6));
        // A nonsense speed leaves the length alone rather than dividing by zero.
        assert_eq!(playing_time(Duration::from_secs(3), 0.0), Duration::from_secs(3));
    }
}
