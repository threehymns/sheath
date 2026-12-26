use ghostty_vt::terminal::{Point, PointCoordinate};

use super::Engine;

const URI_BUF_INITIAL: usize = 256;

struct UriBuf(Vec<u8>);

impl UriBuf {
    fn new() -> UriBuf {
        UriBuf(vec![0u8; URI_BUF_INITIAL])
    }

    fn read<'a>(&'a mut self, engine: &Engine, at: (u16, u16)) -> Option<&'a [u8]> {
        let point = Point::Viewport(PointCoordinate {
            x: at.0,
            y: u32::from(at.1),
        });
        let cell = engine.vt.grid_ref(point).ok()?;
        loop {
            match cell.hyperlink_uri(&mut self.0) {
                Ok(0) => return None,
                Ok(len) => return Some(&self.0[..len]),
                Err(ghostty_vt::Error::OutOfSpace { required }) => {
                    if required <= self.0.len() {
                        return None;
                    }
                    self.0.resize(required, 0);
                }
                Err(_) => return None,
            }
        }
    }
}

impl Engine {
    /// The cells a link covers on its row: the hovered cell's link, walked out while the URI
    /// stays the same.
    pub fn hyperlink_span(&self, at: (u16, u16)) -> Option<(u16, u16)> {
        let mut buf = UriBuf::new();
        let uri = buf.read(self, at)?;
        if std::str::from_utf8(uri).is_err() {
            return None;
        }
        let mut other = UriBuf::new();
        let mut same = |col: u16| {
            other
                .read(self, (col, at.1))
                .is_some_and(|bytes| bytes == uri)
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
        let mut buf = UriBuf::new();
        let uri = buf.read(self, at)?;
        String::from_utf8(uri.to_vec()).ok()
    }
}
