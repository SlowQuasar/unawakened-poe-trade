//! Draws egui's triangles on the CPU. A graphics driver would cost far more memory than this small window is worth.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use egui::epaint::{ImageData, Mesh, Primitive, Vertex};
use egui::{ClippedPrimitive, Color32, TextureId, TexturesDelta};

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}

#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, Texture>,
}

/// Opaque 0x00RRGGBB pixels, top row first.
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
}

struct Clip {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Sub-pixel steps. Whole numbers make neighbouring triangles agree on their shared edge.
const SUB: i64 = 256;

impl Raster {
    pub fn update_textures(&mut self, delta: &mut TexturesDelta) {
        for (id, change) in delta.set.drain().flat_map(|(id, all)| all.into_iter().map(move |one| (id, one))) {
            let ImageData::Color(image) = &change.image;
            match change.pos {
                None => {
                    self.textures.insert(id, Texture { size: image.resolution(), pixels: image.pixels().to_vec() });
                }
                Some([x, y]) => {
                    let Some(texture) = self.textures.get_mut(&id) else { continue };
                    for (row, source) in image.pixels().chunks_exact(image.width()).enumerate() {
                        let start = (y + row) * texture.size[0] + x;
                        texture.pixels[start..start + source.len()].copy_from_slice(source);
                    }
                }
            }
        }
    }

    /// Call after painting: the last frame may still use what is freed here.
    pub fn free_textures(&mut self, delta: &mut TexturesDelta) {
        for id in delta.free.drain() {
            self.textures.remove(&id);
        }
    }

    /// Identifies what `paint` would draw, to skip a frame that looks like the last one.
    /// Changed textures are not part of it.
    pub fn fingerprint(primitives: &[ClippedPrimitive], scale: f32) -> u64 {
        let mut hash = DefaultHasher::new();
        scale.to_bits().hash(&mut hash);
        for ClippedPrimitive { clip_rect, primitive } in primitives {
            let Primitive::Mesh(mesh) = primitive else { continue };
            [clip_rect.min, clip_rect.max].map(|p| [p.x.to_bits(), p.y.to_bits()]).hash(&mut hash);
            mesh.texture_id.hash(&mut hash);
            mesh.indices.hash(&mut hash);
            for v in &mesh.vertices {
                [v.pos.x, v.pos.y, v.uv.x, v.uv.y].map(f32::to_bits).hash(&mut hash);
                v.color.hash(&mut hash);
            }
        }
        hash.finish()
    }

    pub fn paint(&self, canvas: &mut Canvas, primitives: &[ClippedPrimitive], scale: f32, background: Color32) {
        canvas.pixels.fill(pack(background));
        for primitive in primitives {
            let Primitive::Mesh(mesh) = &primitive.primitive else { continue };
            let rect = primitive.clip_rect;
            let clip = Clip {
                left: ((rect.min.x * scale).round() as i32).max(0),
                top: ((rect.min.y * scale).round() as i32).max(0),
                right: ((rect.max.x * scale).round() as i32).min(canvas.width as i32),
                bottom: ((rect.max.y * scale).round() as i32).min(canvas.height as i32),
            };
            if clip.left < clip.right && clip.top < clip.bottom {
                self.mesh(canvas, mesh, scale, &clip);
            }
        }
    }

    fn mesh(&self, canvas: &mut Canvas, mesh: &Mesh, scale: f32, clip: &Clip) {
        let Some(texture) = self.textures.get(&mesh.texture_id) else { return };
        for corner in mesh.indices.chunks_exact(3) {
            let at = |i: usize| mesh.vertices[corner[i] as usize];
            triangle(canvas, texture, [at(0), at(1), at(2)], scale, clip);
        }
    }
}

fn triangle(canvas: &mut Canvas, texture: &Texture, mut v: [Vertex; 3], scale: f32, clip: &Clip) {
    if v.iter().all(|v| v.color == Color32::TRANSPARENT) {
        return;
    }
    let point = |v: &Vertex| {
        ((v.pos.x * scale * SUB as f32).round() as i64, (v.pos.y * scale * SUB as f32).round() as i64)
    };
    let mut p = v.each_ref().map(point);
    let mut area = cross(p[0], p[1], p[2]);
    if area == 0 {
        return;
    }
    if area < 0 {
        v.swap(1, 2);
        p.swap(1, 2);
        area = -area;
    }

    let low = |f: fn(&(i64, i64)) -> i64| p.iter().map(f).min().unwrap().div_euclid(SUB) as i32;
    let high = |f: fn(&(i64, i64)) -> i64| p.iter().map(f).max().unwrap().div_euclid(SUB) as i32 + 1;
    let (left, right) = (low(|p| p.0).max(clip.left), high(|p| p.0).min(clip.right));
    let (top, bottom) = (low(|p| p.1).max(clip.top), high(|p| p.1).min(clip.bottom));
    if left >= right || top >= bottom {
        return;
    }

    // Weight of each corner at the first pixel centre, and its change per pixel.
    let first = (left as i64 * SUB + SUB / 2, top as i64 * SUB + SUB / 2);
    let edges = [(p[1], p[2]), (p[2], p[0]), (p[0], p[1])];
    let mut row = edges.map(|(a, b)| cross(a, b, first));
    let step_x = edges.map(|(a, b)| -(b.1 - a.1) * SUB);
    let step_y = edges.map(|(a, b)| (b.0 - a.0) * SUB);
    // A pixel exactly on an edge belongs to only one of the two triangles sharing it.
    let limit = edges.map(|(a, b)| if b.1 < a.1 || (b.1 == a.1 && b.0 > a.0) { 0 } else { 1 });

    let flat = v[0].color == v[1].color
        && v[1].color == v[2].color
        && v[0].uv == v[1].uv
        && v[1].uv == v[2].uv;
    let [tw, th] = texture.size.map(|n| n as f32);
    let flat_color = multiply(texture.sample(v[0].uv.x * tw, v[0].uv.y * th), v[0].color);

    let corners = v.map(|v| {
        let [r, g, b, a] = v.color.to_array().map(f32::from);
        [r, g, b, a, v.uv.x * tw, v.uv.y * th]
    });
    let inverse = 1.0 / area as f32;
    let blend_corners = |w: [i64; 3]| -> [f32; 6] {
        let w = w.map(|w| w as f32 * inverse);
        std::array::from_fn(|i| corners[0][i] * w[0] + corners[1][i] * w[1] + corners[2][i] * w[2])
    };
    let slope = blend_corners(step_x);

    for y in top..bottom {
        // The pixels of this row inside all three edges, counted from `left`.
        let (mut from, mut to) = (0, (right - left) as i64);
        for i in 0..3 {
            let missing = limit[i] - row[i];
            match step_x[i] {
                0 if missing > 0 => to = 0,
                0 => {}
                step if step > 0 => from = from.max(-(-missing).div_euclid(step)),
                step => to = to.min((-missing).div_euclid(-step) + 1),
            }
        }
        if from < to {
            let start = y as usize * canvas.width + left as usize;
            let pixels = &mut canvas.pixels[start + from as usize..start + to as usize];
            if !flat {
                let mut value = blend_corners(std::array::from_fn(|i| row[i] + step_x[i] * from));
                for pixel in pixels {
                    let texel = texture.sample(value[4], value[5]);
                    // Most of a letter's box is empty.
                    if texel != Color32::TRANSPARENT {
                        let [r, g, b, a] = [value[0], value[1], value[2], value[3]].map(|c| (c + 0.5) as u8);
                        *pixel = over(*pixel, multiply(texel, Color32::from_rgba_premultiplied(r, g, b, a)));
                    }
                    (0..6).for_each(|i| value[i] += slope[i]);
                }
            } else if flat_color.a() == 255 {
                pixels.fill(pack(flat_color));
            } else {
                pixels.iter_mut().for_each(|pixel| *pixel = over(*pixel, flat_color));
            }
        }
        (0..3).for_each(|i| row[i] += step_y[i]);
    }
}

impl Texture {
    /// Bilinear, with coordinates in texels. Text lands on texel centres, so it stays sharp.
    fn sample(&self, x: f32, y: f32) -> Color32 {
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = ((x - x.floor()) * 256.0, (y - y.floor()) * 256.0);
        let (fx, fy) = (fx.round() as u32, fy.round() as u32);
        let (x, y) = (x.floor() as isize, y.floor() as isize);
        let texel = |dx: isize, dy: isize| {
            let column = (x + dx).clamp(0, self.size[0] as isize - 1) as usize;
            let line = (y + dy).clamp(0, self.size[1] as isize - 1) as usize;
            self.pixels[line * self.size[0] + column]
        };
        match (fx, fy) {
            (0, 0) => texel(0, 0),
            _ => {
                let weights = [(256 - fx) * (256 - fy), fx * (256 - fy), (256 - fx) * fy, fx * fy];
                let texels = [texel(0, 0), texel(1, 0), texel(0, 1), texel(1, 1)].map(|t| t.to_array());
                let [r, g, b, a] = std::array::from_fn(|c| {
                    let sum: u32 = (0..4).map(|i| texels[i][c] as u32 * weights[i]).sum();
                    ((sum + 32768) >> 16) as u8
                });
                Color32::from_rgba_premultiplied(r, g, b, a)
            }
        }
    }
}

fn cross(a: (i64, i64), b: (i64, i64), c: (i64, i64)) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

fn scale_byte(a: u32, b: u32) -> u32 {
    (a * b + 127) / 255
}

fn multiply(a: Color32, b: Color32) -> Color32 {
    if a == Color32::WHITE {
        return b;
    }
    let (a, b) = (a.to_array(), b.to_array());
    let [r, g, b, a] = std::array::from_fn(|i| scale_byte(a[i] as u32, b[i] as u32) as u8);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

fn pack(color: Color32) -> u32 {
    (color.r() as u32) << 16 | (color.g() as u32) << 8 | color.b() as u32
}

fn over(below: u32, color: Color32) -> u32 {
    match color.a() {
        255 => pack(color),
        alpha => {
            let rest = 255 - alpha as u32;
            let channel = |shift: u32, add: u8| (add as u32 + scale_byte(below >> shift & 255, rest)).min(255) << shift;
            channel(16, color.r()) | channel(8, color.g()) | channel(0, color.b())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ColorImage, ImageDelta};
    use egui::{Rect, TextureOptions, pos2};

    const ID: TextureId = TextureId::Managed(0);

    fn raster(size: [usize; 2], pixels: Vec<Color32>) -> Raster {
        let mut delta = TexturesDelta::default();
        delta.push(ID, ImageDelta::full(ColorImage::new(size, pixels), TextureOptions::LINEAR));
        let mut raster = Raster::default();
        raster.update_textures(&mut delta);
        raster
    }

    fn draw(raster: &Raster, size: usize, mesh: Mesh, clip: Rect) -> Vec<u32> {
        let mut pixels = vec![0; size * size];
        let mut canvas = Canvas { pixels: &mut pixels, width: size, height: size };
        let primitive = ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) };
        raster.paint(&mut canvas, &[primitive], 1.0, Color32::BLACK);
        pixels
    }

    fn all(size: f32) -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(size, size))
    }

    #[test]
    fn halves_of_a_see_through_square_never_overlap_or_leave_gaps() {
        let raster = raster([1, 1], vec![Color32::WHITE]);
        for (from, to) in [(1.0, 7.0), (1.5, 6.5), (0.3, 7.9)] {
            let mut mesh = Mesh::with_texture(ID);
            mesh.add_colored_rect(Rect::from_min_max(pos2(from, from), pos2(to, to)), Color32::from_white_alpha(100));
            let pixels = draw(&raster, 8, mesh, all(8.0));
            for (i, &pixel) in pixels.iter().enumerate() {
                let inside = |n: usize| (from..to).contains(&(n as f32 + 0.5));
                let expected = if inside(i % 8) && inside(i / 8) { 0x646464 } else { 0 };
                assert_eq!(pixel, expected, "pixel {},{}", i % 8, i / 8);
            }
        }
    }

    #[test]
    fn fingerprint_sees_every_visible_change() {
        let square = |to: f32, color| {
            let mut mesh = Mesh::with_texture(ID);
            mesh.add_colored_rect(all(to), color);
            vec![ClippedPrimitive { clip_rect: all(8.0), primitive: Primitive::Mesh(mesh) }]
        };
        let base = Raster::fingerprint(&square(4.0, Color32::RED), 1.0);
        assert_eq!(base, Raster::fingerprint(&square(4.0, Color32::RED), 1.0));
        assert_ne!(base, Raster::fingerprint(&square(5.0, Color32::RED), 1.0));
        assert_ne!(base, Raster::fingerprint(&square(4.0, Color32::BLUE), 1.0));
        assert_ne!(base, Raster::fingerprint(&square(4.0, Color32::RED), 1.25));
    }

    #[test]
    fn clip_cuts_and_texture_is_copied_exactly() {
        let colors: Vec<_> = (0..16).map(|i| Color32::from_rgb(i * 16, 255 - i * 16, i)).collect();
        let raster = raster([4, 4], colors.clone());
        let mut mesh = Mesh::with_texture(ID);
        mesh.add_rect_with_uv(all(4.0), all(1.0), Color32::WHITE);
        let pixels = draw(&raster, 4, mesh, Rect::from_min_max(pos2(0.0, 0.0), pos2(3.0, 4.0)));
        for (i, &pixel) in pixels.iter().enumerate() {
            assert_eq!(pixel, if i % 4 == 3 { 0 } else { pack(colors[i]) });
        }
    }
}
