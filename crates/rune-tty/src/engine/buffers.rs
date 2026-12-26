use ghostty_vt::mouse;

pub struct Buffers {
    pub parse: Vec<u8>,
    pub replies: Vec<u8>,
    pub pointer: mouse::Event,
    pub pointer_bytes: Vec<u8>,
}

impl Buffers {
    pub fn new() -> Result<Buffers, ghostty_vt::Error> {
        Ok(Buffers {
            parse: Vec::new(),
            replies: Vec::new(),
            pointer: mouse::Event::new()?,
            pointer_bytes: Vec::new(),
        })
    }
}
