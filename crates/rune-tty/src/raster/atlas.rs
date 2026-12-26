use std::collections::HashMap;

use harfrust::{FontRef as ShapeFace, ShapeOptions, ShaperData, UnicodeBuffer};
use swash::FontRef;
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Scaler, Source, StrikeWith};
use unicode_segmentation::UnicodeSegmentation;

use crate::grid::Frame;

const PRIMARY: &[u8] = crate::FONTS[1];

pub fn ascii_run(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
}

pub struct Glyph {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub color: bool,
}

pub struct Placed {
    pub x: i32,
    pub slot: usize,
}

struct Face {
    swash: FontRef<'static>,
    shaping: Option<(ShapeFace<'static>, ShaperData)>,
}

struct Drawn {
    size: u32,
    bold: bool,
    placed: Vec<Placed>,
}

#[derive(Clone)]
struct Shape {
    face: usize,
    upem: u16,
    glyphs: Vec<(u16, i32)>,
}

struct AsciiGlyphs {
    size: u32,
    bold: bool,
    slots: [u32; 128],
}

const ASCII_UNLOADED: u32 = u32::MAX;
const ASCII_MISSING: u32 = u32::MAX - 1;

const MAX_CACHED: usize = 32_768;

#[derive(Default)]
struct GlyphCaches {
    size: Option<u32>,
    images: HashMap<(usize, u16, u32, bool), Option<usize>>,
    slots: Vec<Option<Glyph>>,
    placed: HashMap<Box<str>, Vec<Drawn>>,
    ascii: Vec<AsciiGlyphs>,
}

impl GlyphCaches {
    fn for_size(&mut self, size: u32) {
        if self.size != Some(size) {
            *self = GlyphCaches {
                size: Some(size),
                ..GlyphCaches::default()
            };
        }
    }
}

pub struct Atlas {
    faces: Vec<Face>,
    emoji: Option<usize>,
    fallback: Option<usize>,
    context: ScaleContext,
    shapes: HashMap<Box<str>, Option<Shape>>,
    glyphs: GlyphCaches,
}

impl Atlas {
    pub fn new() -> Atlas {
        let mut atlas = Atlas {
            faces: vec![face(PRIMARY).expect("the pane's mono face")],
            emoji: None,
            fallback: None,
            context: ScaleContext::new(),
            shapes: HashMap::new(),
            glyphs: GlyphCaches::default(),
        };
        if let Some(emoji) = crate::fonts::emoji_face().and_then(face) {
            atlas.emoji = Some(atlas.faces.len());
            atlas.faces.push(emoji);
        }
        if let Some(fallback) = crate::fonts::fallback_face().and_then(face) {
            atlas.fallback = Some(atlas.faces.len());
            atlas.faces.push(fallback);
        }
        atlas
    }

    pub fn preload(&mut self, frame: &Frame, size: u32, bands: &[usize]) {
        self.glyphs.for_size(size);
        for &band in bands {
            let Some(line) = super::band_line(frame, band) else {
                continue;
            };
            for run in &line.runs {
                let text = line.text.get(run.start..run.end).unwrap_or_default();
                if ascii_run(text) {
                    self.preload_ascii(text, size, run.pen.bold);
                    continue;
                }
                for cluster in text.graphemes(true) {
                    self.load(cluster, size, run.pen.bold);
                }
            }
        }
    }

    pub fn cluster(&self, cluster: &str, size: u32, bold: bool) -> &[Placed] {
        let Some(drawn) = self.glyphs.placed.get(cluster) else {
            return &[];
        };
        drawn
            .iter()
            .find(|drawn| drawn.size == size && drawn.bold == bold)
            .map_or(&[], |drawn| drawn.placed.as_slice())
    }

    pub fn glyph(&self, slot: usize) -> Option<&Glyph> {
        self.glyphs.slots.get(slot).and_then(Option::as_ref)
    }

    pub fn ascii_glyph(&self, byte: u8, size: u32, bold: bool) -> Option<usize> {
        let set = self
            .glyphs
            .ascii
            .iter()
            .find(|set| set.size == size && set.bold == bold)?;
        match set.slots.get(usize::from(byte)).copied()? {
            ASCII_UNLOADED | ASCII_MISSING => None,
            slot => Some(slot as usize),
        }
    }

    pub(crate) fn clear_if_over_cap(&mut self) {
        if self.glyphs.slots.len() <= MAX_CACHED && self.shapes.len() <= MAX_CACHED {
            return;
        }
        self.clear_caches();
    }

    pub(crate) fn clear_caches(&mut self) {
        self.shapes.clear();
        self.glyphs = GlyphCaches::default();
    }

    #[cfg(test)]
    pub(crate) fn cache_sizes(&self) -> (usize, usize, usize, usize, usize, usize, usize) {
        let glyphs = &self.glyphs;
        (
            glyphs.slots.iter().filter(|slot| slot.is_some()).count(),
            glyphs.slots.len(),
            glyphs.images.len(),
            glyphs.placed.len(),
            glyphs.ascii.len(),
            glyphs.placed.values().map(|drawn| drawn.len()).sum(),
            glyphs
                .slots
                .iter()
                .flatten()
                .map(|glyph| glyph.pixels.len())
                .sum(),
        )
    }

    #[cfg(test)]
    pub(crate) fn shaped_clusters(&self) -> usize {
        self.shapes.len()
    }

    fn preload_ascii(&mut self, text: &str, size: u32, bold: bool) {
        for byte in text.bytes() {
            if byte != b' ' {
                self.ascii_slot(byte, size, bold);
            }
        }
    }

    fn ascii_slot(&mut self, byte: u8, size: u32, bold: bool) -> u32 {
        if !byte.is_ascii() {
            return ASCII_MISSING;
        }
        let at = match self
            .glyphs
            .ascii
            .iter()
            .position(|set| set.size == size && set.bold == bold)
        {
            Some(at) => at,
            None => {
                self.glyphs.ascii.push(AsciiGlyphs {
                    size,
                    bold,
                    slots: [ASCII_UNLOADED; 128],
                });
                self.glyphs.ascii.len() - 1
            }
        };
        let slot = self.glyphs.ascii[at].slots[usize::from(byte)];
        if slot != ASCII_UNLOADED {
            return slot;
        }
        let cluster = char::from(byte).to_string();
        let placed = self.place(&cluster, size, bold);
        let slot = placed
            .first()
            .map_or(ASCII_MISSING, |placed| placed.slot as u32);
        let drawn = self.glyphs.placed.entry(cluster.into()).or_default();
        if !drawn
            .iter()
            .any(|drawn| drawn.size == size && drawn.bold == bold)
        {
            drawn.push(Drawn { size, bold, placed });
        }
        self.glyphs.ascii[at].slots[usize::from(byte)] = slot;
        slot
    }

    fn load(&mut self, cluster: &str, size: u32, bold: bool) {
        let drawn = self.glyphs.placed.get(cluster).is_some_and(|drawn| {
            drawn
                .iter()
                .any(|drawn| drawn.size == size && drawn.bold == bold)
        });
        if drawn {
            return;
        }
        let placed = self.place(cluster, size, bold);
        self.glyphs
            .placed
            .entry(cluster.into())
            .or_default()
            .push(Drawn { size, bold, placed });
    }

    fn place(&mut self, cluster: &str, size: u32, bold: bool) -> Vec<Placed> {
        let Some(shape) = self.shape(cluster) else {
            return Vec::new();
        };
        let scale = size as f32 / f32::from(shape.upem);
        let mut placed = Vec::with_capacity(shape.glyphs.len());
        for (id, pen) in shape.glyphs {
            if let Some(slot) = self.image(shape.face, id, size, bold) {
                placed.push(Placed {
                    x: (pen as f32 * scale).round() as i32,
                    slot,
                });
            }
        }
        placed
    }

    fn shape(&mut self, cluster: &str) -> Option<Shape> {
        if let Some(shape) = self.shapes.get(cluster) {
            return shape.clone();
        }
        let shape = self.shaped(cluster);
        self.shapes.insert(cluster.into(), shape.clone());
        shape
    }

    fn shaped(&self, cluster: &str) -> Option<Shape> {
        let mut chars = cluster.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return self.faces_for(cluster).into_iter().find_map(|face| {
                let font = &self.faces[face];
                let id = font.swash.charmap().map(ch);
                (id != 0).then(|| Shape {
                    face,
                    upem: font.swash.metrics(&[]).units_per_em,
                    glyphs: vec![(id, 0)],
                })
            });
        }
        self.faces_for(cluster).into_iter().find_map(|face| {
            let (glyphs, upem) = shape(&self.faces[face], cluster)?;
            Some(Shape { face, upem, glyphs })
        })
    }

    fn faces_for(&self, cluster: &str) -> Vec<usize> {
        let emoji_first = cluster.contains('\u{fe0f}');
        let mut faces = Vec::with_capacity(self.faces.len());
        if emoji_first && let Some(emoji) = self.emoji {
            faces.push(emoji);
        }
        faces.push(0);
        if !emoji_first && let Some(emoji) = self.emoji {
            faces.push(emoji);
        }
        if let Some(fallback) = self.fallback
            && !faces.contains(&fallback)
        {
            faces.push(fallback);
        }
        faces
    }

    fn image(&mut self, face: usize, id: u16, size: u32, bold: bool) -> Option<usize> {
        let key = (face, id, size, bold);
        if let Some(slot) = self.glyphs.images.get(&key) {
            return *slot;
        }
        let slot = self.rasterize(face, id, size, bold).map(|glyph| {
            self.glyphs.slots.push(Some(glyph));
            self.glyphs.slots.len() - 1
        });
        self.glyphs.images.insert(key, slot);
        slot
    }

    fn rasterize(&mut self, face: usize, id: u16, size: u32, bold: bool) -> Option<Glyph> {
        let font = self.faces[face].swash;
        let mut scaler = self.context.builder(font).size(size as f32).build();
        if let Some(glyph) = color(&mut scaler, id) {
            return Some(glyph);
        }
        let mut render = Render::new(&[Source::Outline]);
        if bold {
            render.embolden(size as f32 * 0.03);
        }
        let image = render.render(&mut scaler, id)?;
        if image.content != Content::Mask
            || image.placement.width == 0
            || image.placement.height == 0
        {
            return None;
        }
        Some(Glyph {
            left: image.placement.left,
            top: image.placement.top,
            width: image.placement.width,
            height: image.placement.height,
            pixels: image.data,
            color: false,
        })
    }
}

fn face(bytes: &'static [u8]) -> Option<Face> {
    let shaping = ShapeFace::from_index(bytes, 0).ok().map(|font| {
        let data = ShaperData::new(&font);
        (font, data)
    });
    Some(Face {
        swash: FontRef::from_index(bytes, 0)?,
        shaping,
    })
}

fn shape(face: &Face, cluster: &str) -> Option<(Vec<(u16, i32)>, u16)> {
    let (font, data) = face.shaping.as_ref()?;
    let shaper = data.shaper(font).build();
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(cluster);
    buffer.guess_segment_properties();
    let shaped = shaper.shape(buffer, ShapeOptions::new());
    let mut glyphs = Vec::with_capacity(shaped.glyph_infos().len());
    let mut pen = 0;
    for (info, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let id = u16::try_from(info.glyph_id).ok()?;
        if id == 0 {
            return None;
        }
        glyphs.push((id, pen + position.x_offset));
        pen += position.x_advance;
    }
    let upem = face.swash.metrics(&[]).units_per_em;
    (!glyphs.is_empty()).then_some((glyphs, upem))
}

fn color(scaler: &mut Scaler, id: u16) -> Option<Glyph> {
    if !scaler.has_color_bitmaps() && !scaler.has_color_outlines() {
        return None;
    }
    let image = Render::new(&[
        Source::ColorOutline(0),
        Source::ColorBitmap(StrikeWith::BestFit),
    ])
    .render(scaler, id)?;
    let (width, height) = (image.placement.width, image.placement.height);
    if image.content != Content::Color
        || width == 0
        || height == 0
        || image.data.len() != (width * height * 4) as usize
    {
        return None;
    }
    Some(Glyph {
        left: image.placement.left,
        top: image.placement.top,
        width,
        height,
        pixels: image.data,
        color: true,
    })
}
