use rune::Icon;

pub static HOUSE: Icon = Icon {
    name: "sheath-house",
    view: 16.0,
    body: r#"<path d="M2.5 7.25 8 2.5l5.5 4.75V13.5H2.5V7.25Z" stroke="currentColor" stroke-linejoin="round"/><path d="M6 13.5V9.25h4v4.25" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static DESKTOP: Icon = Icon {
    name: "sheath-desktop",
    view: 16.0,
    body: r#"<rect x="1.75" y="3" width="12.5" height="8" rx="1" stroke="currentColor"/><path d="M6 14h4M8 11v3" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static DOCUMENTS: Icon = Icon {
    name: "sheath-documents",
    view: 16.0,
    body: r#"<path d="M4.5 1.5h5l3 3v10h-8v-13Z" stroke="currentColor" stroke-linejoin="round"/><path d="M9.5 1.5v3h3M6.5 8h4M6.5 10.5h4" stroke="currentColor" stroke-linecap="round"/> "#,
};

pub static DOWNLOADS: Icon = Icon {
    name: "sheath-downloads",
    view: 16.0,
    body: r#"<path d="M8 2.5v7.5M5.25 7.5 8 10.25 10.75 7.5M2.5 13.5h11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static PICTURES: Icon = Icon {
    name: "sheath-pictures",
    view: 16.0,
    body: r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor"/><circle cx="5.75" cy="6" r="1" fill="currentColor"/><path d="M2.5 11.5 6 8l2 2 2-2 3.5 3.5" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static DRIVE: Icon = Icon {
    name: "sheath-drive",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor"/><path d="M2 9.5h12" stroke="currentColor"/><circle cx="11.25" cy="6.25" r=".75" fill="currentColor"/>"#,
};

pub static DISC: Icon = Icon {
    name: "sheath-disc",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor"/><circle cx="8" cy="8" r="1.75" stroke="currentColor"/><path d="M8 2.5v2M8 11.5v2" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static PHONE: Icon = Icon {
    name: "sheath-phone",
    view: 16.0,
    body: r#"<rect x="4.25" y="1.75" width="7.5" height="12.5" rx="1.5" stroke="currentColor"/><path d="M7 4h2M7.25 12h1.5" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CAMERA: Icon = Icon {
    name: "sheath-camera",
    view: 16.0,
    body: r#"<path d="M2 5.5h2.25L5.5 3.75h5L11.75 5.5H14v7.5H2V5.5Z" stroke="currentColor" stroke-linejoin="round"/><circle cx="8" cy="9.25" r="2.25" stroke="currentColor"/>"#,
};

pub static EJECT: Icon = Icon {
    name: "sheath-eject",
    view: 16.0,
    body: r#"<path d="M8 2.75 12.25 8.5H3.75L8 2.75Z" stroke="currentColor" stroke-linejoin="round"/><path d="M3.5 11.5h9" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static GRIP: Icon = Icon {
    name: "sheath-grip",
    view: 16.0,
    body: r#"<circle cx="6" cy="4" r="1" fill="currentColor"/><circle cx="10" cy="4" r="1" fill="currentColor"/><circle cx="6" cy="8" r="1" fill="currentColor"/><circle cx="10" cy="8" r="1" fill="currentColor"/><circle cx="6" cy="12" r="1" fill="currentColor"/><circle cx="10" cy="12" r="1" fill="currentColor"/>"#,
};

pub static UNDO: Icon = Icon {
    name: "sheath-undo",
    view: 16.0,
    body: r#"<path d="M13.5 12.5a5.5 5.5 0 0 0-5.5-5.5H3M6 4 3 7l3 3" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHEVRON_LEFT: Icon = Icon {
    name: "sheath-chevron-left",
    view: 16.0,
    body: r#"<path d="M10 3.5 5.5 8l4.5 4.5" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "sheath-chevron-right",
    view: 16.0,
    body: r#"<path d="M6 3.5 10.5 8 6 12.5" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_UP: Icon = Icon {
    name: "sheath-arrow-up",
    view: 16.0,
    body: r#"<path d="M8 13V3M4 7l4-4 4 4" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_DOWN: Icon = Icon {
    name: "sheath-arrow-down",
    view: 16.0,
    body: r#"<path d="M8 3v10M4 9l4 4 4-4" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static REFRESH: Icon = Icon {
    name: "sheath-refresh",
    view: 16.0,
    body: r#"<path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3M13.5 2.5v3h-3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static INSPECTOR: Icon = Icon {
    name: "sheath-inspector",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor"/><path d="M9.75 3.5v9" stroke="currentColor"/>"#,
};

pub static LINK: Icon = Icon {
    name: "sheath-link",
    view: 16.0,
    body: r#"<path d="M6.75 9.25 9.25 6.75M7 4.5 8.25 3.25a2.47 2.47 0 0 1 3.5 3.5L10.5 8M9 11.5l-1.25 1.25a2.47 2.47 0 0 1-3.5-3.5L5.5 8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SCISSORS: Icon = Icon {
    name: "sheath-scissors",
    view: 16.0,
    body: r#"<circle cx="4" cy="12" r="1.9" stroke="currentColor"/><circle cx="4" cy="4" r="1.9" stroke="currentColor"/><path d="M5.5 5.2 13 12.5M13 3.5 5.5 10.8" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CLIPBOARD: Icon = Icon {
    name: "sheath-clipboard",
    view: 16.0,
    body: r#"<path d="M5.5 3H3.75v11h8.5V3H10.5" stroke="currentColor" stroke-linejoin="round"/><rect x="5.5" y="1.75" width="5" height="2.5" rx=".75" stroke="currentColor"/><path d="M6 8h4M6 10.5h4" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static GRID: Icon = Icon {
    name: "sheath-grid",
    view: 16.0,
    body: r#"<rect x="2" y="2" width="5" height="5" rx="1" stroke="currentColor"/><rect x="9" y="2" width="5" height="5" rx="1" stroke="currentColor"/><rect x="2" y="9" width="5" height="5" rx="1" stroke="currentColor"/><rect x="9" y="9" width="5" height="5" rx="1" stroke="currentColor"/>"#,
};

pub static LIST: Icon = Icon {
    name: "sheath-list",
    view: 16.0,
    body: r#"<path d="M5.5 4h8M5.5 8h8M5.5 12h8" stroke="currentColor" stroke-linecap="round"/><circle cx="2.75" cy="4" r=".75" fill="currentColor"/><circle cx="2.75" cy="8" r=".75" fill="currentColor"/><circle cx="2.75" cy="12" r=".75" fill="currentColor"/>"#,
};

pub static TERMINAL: Icon = Icon {
    name: "sheath-terminal",
    view: 16.0,
    body: r#"<rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.75" stroke="currentColor"/><path d="M4.5 6.25 6.75 8.25 4.5 10.25M8.25 10.25h3.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHECK_SQUARE: Icon = Icon {
    name: "sheath-check-square",
    view: 16.0,
    body: r#"<rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2.5" stroke="currentColor"/><path d="M5.5 8.25 7.25 10l3.25-4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SQUARE: Icon = Icon {
    name: "sheath-square",
    view: 16.0,
    body: r#"<rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2.5" stroke="currentColor"/>"#,
};

pub static HALF_SQUARE: Icon = Icon {
    name: "sheath-half-square",
    view: 16.0,
    body: r#"<rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2.5" stroke="currentColor"/><path d="M8 3h3.25a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H8V3Z" fill="currentColor"/>"#,
};

pub static CHEVRON_DOWN: Icon = Icon {
    name: "sheath-chevron-down",
    view: 16.0,
    body: r#"<path d="M3.5 6 8 10.5 12.5 6" stroke="currentColor" stroke-width="1" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static X: Icon = Icon {
    name: "sheath-x",
    view: 16.0,
    body: r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static FOLDER_PLUS: Icon = Icon {
    name: "sheath-folder-plus",
    view: 16.0,
    body: r#"<path d="M1.75 13.25v-10h4.5l1.5 1.5h6.5v8.5h-12.5Z" stroke="currentColor" stroke-linejoin="round"/><path d="M8 6.75v3.5M6.25 8.5h3.5" stroke="currentColor" stroke-linecap="round"/>"#,
};
