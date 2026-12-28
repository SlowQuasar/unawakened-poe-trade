//! Draws the overlay into PNG files, to look at it without a game or a screen.
//! Run: SNAPSHOT_DIR=out UNAWAKENED_DATA=testdata cargo test -p unawakened-native snapshot

use egui::{Color32, Rect, pos2, vec2};

use crate::raster::{Canvas, Raster};
use crate::{font, ui};

pub fn save(name: &str, overlay: &mut ui::Overlay, size: [usize; 2], scale: f32) {
    let Some(dir) = std::env::var_os("SNAPSHOT_DIR") else { return };
    let egui = egui::Context::default();
    font::install(&egui);
    egui.set_visuals(egui::Visuals::dark());
    let [width, height] = size;
    let mut raster = Raster::default();
    let mut pixels = vec![0; width * height];
    // The second frame has the final layout.
    for _ in 0..3 {
        let points = vec2(width as f32, height as f32) / scale;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), points)),
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let mut output = egui.run_ui(input, |ui| overlay.ui(ui));
        let shapes = egui.tessellate(output.shapes, output.pixels_per_point);
        raster.update_textures(&mut output.textures_delta);
        let started = std::time::Instant::now();
        let mut canvas = Canvas { pixels: &mut pixels, width, height };
        raster.paint(&mut canvas, &shapes, output.pixels_per_point, Color32::BLACK);
        println!("{name}: painted in {:?}", started.elapsed());
        raster.free_textures(&mut output.textures_delta);
    }

    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
}
