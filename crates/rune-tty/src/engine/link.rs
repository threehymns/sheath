//! The hyperlink a cell carries (OSC 8), which a Cmd/Ctrl+click opens. Ghostty stores the URI
//! with the cells themselves, so this reads it back the same way the selection reads text.

use ghostty_vt::terminal::{Point, PointCoordinate};

use super::Engine;

impl Engine {
    /// The cells a link covers on its row: the hovered cell's link, walked out while the URI
    /// stays the same. The call allocates its two URI buffers (256 bytes each, grown only
    /// when a URI needs more) and every step then reuses the second one to compare URI
    /// bytes, so steps past that allocate nothing and build no String; the row is the
    /// worst case, and the pane only asks when the pointer moves to another cell.
    pub fn hyperlink_span(&self, at: (u16, u16)) -> Option<(u16, u16)> {
        let mut uri = vec![0u8; 256];
        let len = self.hyperlink_bytes(at, &mut uri)?;
        // The public answer is a String, so a URI that is not one has no span either: the
        // walk compares bytes and must not invent a span for it.
        if std::str::from_utf8(&uri[..len]).is_err() {
            return None;
        }
        let uri = &uri[..len];
        let mut buf = vec![0u8; 256];
        let mut same = |col: u16| {
            self.hyperlink_bytes((col, at.1), &mut buf)
                .is_some_and(|n| buf[..n] == *uri)
        };
        let mut start = at.0;
        while start > 0 && same(start - 1) {
            start -= 1;
        }
        let mut end = at.0;
        while end + 1 < self.cols && same(end + 1) {
            end += 1;
        }
        Some((start, end))
    }

    /// The hyperlink on the cell at a viewport point, if the program attached one with OSC 8.
    pub fn hyperlink_at(&self, at: (u16, u16)) -> Option<String> {
        let mut buf = vec![0u8; 256];
        let len = self.hyperlink_bytes(at, &mut buf)?;
        buf.truncate(len);
        String::from_utf8(buf).ok()
    }

    /// The URI bytes on the cell at a viewport point, written into `buf` and measured by
    /// the returned length: `None` when the cell carries no link. A URI can be longer
    /// than the first guess, and the binding says how much it needs, so `buf` grows to
    /// fit and is handed back for the next cell.
    fn hyperlink_bytes(&self, at: (u16, u16), buf: &mut Vec<u8>) -> Option<usize> {
        let point = Point::Viewport(PointCoordinate {
            x: at.0,
            y: u32::from(at.1),
        });
        let cell = self.vt.grid_ref(point).ok()?;
        loop {
            match cell.hyperlink_uri(buf) {
                Ok(0) => return None,
                Ok(len) => return Some(len),
                Err(ghostty_vt::Error::OutOfSpace { required }) => {
                    if required <= buf.len() {
                        return None;
                    }
                    buf.resize(required, 0);
                }
                Err(_) => return None,
            }
        }
    }
}
