pub(crate) const SETTINGS_DIALOG_WIDTH: f32 = 880.0;

pub(crate) const SETTINGS_RAIL: f32 = 220.0;

pub(crate) use actions_ui::settings::ROW_INSET as SETTINGS_ROW_INSET;

pub(crate) const SETTINGS_GUTTER: f32 = 32.0;

pub(crate) const SETTINGS_RADIUS: f32 = 16.0;

// How far the panel sits in from the dialog; the radius loses this much to stay concentric.
pub(crate) const SETTINGS_INSET: f32 = 8.0;

pub(crate) const DONE_SIZE: (f32, f32) = (76.0, 26.0);

pub(crate) const DONE_GAP: f32 = 8.0;

// Room kept around the dialog when the window can hold its full width.
const SETTINGS_MARGIN: f32 = 32.0;

// Tighter margin once the window cannot hold the full dialog and its outer margin.
const SETTINGS_NARROW_MARGIN: f32 = 16.0;
const SETTINGS_MIN_RAIL: f32 = 180.0;
// The panel holds at least this much width before the rail gives up its own.
const SETTINGS_MIN_PANEL: f32 = 540.0;
const SETTINGS_MIN_GUTTER: f32 = 16.0;
// The panel's hairline border and matching inner padding on both sides.
const SETTINGS_PANEL_EDGE: f32 = 2.0;
// Each point the dialog loses below its full width gives up a twentieth of a point of
// gutter, down to SETTINGS_MIN_GUTTER, before the rail starts to narrow.
const SETTINGS_GUTTER_SLOPE: f32 = 20.0;

/// The settings dialog's sizes for the current window width. The full 880-point dialog
/// keeps its margin, gutter and rail; in a narrower window the outer margin, gutter and
/// rail give way first, then the dialog shrinks with the window so its content stays usable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SettingsLayout {
    pub dialog: f32,
    pub rail: f32,
    pub gutter: f32,
    pub card: f32,
    pub margin: f32,
}

impl SettingsLayout {
    pub fn for_window(window_width: f32) -> Self {
        let margin = if window_width >= SETTINGS_DIALOG_WIDTH + 2.0 * SETTINGS_MARGIN {
            SETTINGS_MARGIN
        } else {
            SETTINGS_NARROW_MARGIN
        };
        let dialog = (window_width - 2.0 * margin)
            .clamp(0.0, SETTINGS_DIALOG_WIDTH)
            .floor();
        let rail = (dialog - SETTINGS_MIN_PANEL)
            .clamp(SETTINGS_MIN_RAIL, SETTINGS_RAIL)
            .floor();
        let gutter = (SETTINGS_GUTTER - (SETTINGS_DIALOG_WIDTH - dialog) / SETTINGS_GUTTER_SLOPE)
            .clamp(SETTINGS_MIN_GUTTER, SETTINGS_GUTTER)
            .round();
        let card = (dialog
            - rail
            - SETTINGS_INSET
            - SETTINGS_PANEL_EDGE
            - 2.0 * (gutter - SETTINGS_ROW_INSET))
            .max(0.0);
        Self {
            dialog,
            rail,
            gutter,
            card,
            margin,
        }
    }
}
