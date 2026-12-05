use rune::time::Instant;
use std::time::Duration;

// Seconds a toast stays up, enough to read it and press Copy.
pub const SECONDS: u64 = 20;

pub struct Notice {
    pub file: &'static str,
    pub title: String,
    pub detail: String,
    pub report: String,
    pub shown: Instant,
    pub copied: bool,
    /// Whether the notice waits for the state it reports to change instead of fading on its own.
    /// A problem that leaves a whole section empty should not disappear while it lasts.
    pub sticky: bool,
}

impl Notice {
    pub fn new(file: &'static str, title: String, detail: String, report: String) -> Notice {
        Notice {
            file,
            title,
            detail,
            report,
            shown: Instant::now(),
            copied: false,
            sticky: false,
        }
    }

    /// Keeps the notice up until the state it reports changes, rather than fading after
    /// [`SECONDS`]. The person can still dismiss it.
    pub fn sticky(mut self) -> Notice {
        self.sticky = true;
        self
    }

    pub fn expired(&self) -> bool {
        !self.sticky && self.shown.elapsed() >= Duration::from_secs(SECONDS)
    }

    pub fn key(&self) -> String {
        format!("notice-{}", self.file)
    }

    pub fn clipboard(&self) -> String {
        self.report.clone()
    }
}
