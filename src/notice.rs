use rune_kit::ToastStack;

// Seconds a toast stays up, enough to read it and press Copy.
pub const SECONDS: u64 = 20;

/// The toasts the app shows, timed and stacked by the kit. A notice only says what to show and
/// where its report points; the stack owns how long it has, which one is in front and whether a
/// hidden window, a hovering pointer or a held press is pausing it.
pub type Notices = ToastStack<Notice>;

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub file: &'static str,
    pub title: String,
    pub detail: String,
    pub report: String,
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

    /// How long the toast has before it closes, or `None` when it waits for its state to change.
    pub fn secs(&self) -> Option<f64> {
        (!self.sticky).then_some(SECONDS as f64)
    }

    /// The key copies coalesce on: one toast per file, however often it is reported.
    pub fn key(&self) -> String {
        format!("notice-{}", self.file)
    }

    pub fn clipboard(&self) -> String {
        self.report.clone()
    }
}
