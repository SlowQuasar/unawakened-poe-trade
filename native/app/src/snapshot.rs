//! Draws the overlay into PNG files, to look at it without a game or a screen.
//! Run: SNAPSHOT_DIR=out UNAWAKENED_DATA=testdata cargo test -p unawakened-native snapshot

use std::time::{Duration, Instant};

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
        let started = Instant::now();
        let mut canvas = Canvas { pixels: &mut pixels, width, height };
        raster.paint(&mut canvas, &shapes, output.pixels_per_point, Color32::BLACK);
        println!("{name}: painted in {:?}", started.elapsed());
        raster.free_textures(&mut output.textures_delta);
    }

    // The pointer wanders over the window, as when somebody uses it.
    let (mut layout, mut tessellate, mut paint) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let (mut last, mut painted) = (0, 0);
    let frames = 300;
    let mut moved = vec![0; width * height];
    for n in 0..frames {
        let points = vec2(width as f32, height as f32) / scale;
        let at = n as f32 / frames as f32;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), points)),
            events: vec![egui::Event::PointerMoved(pos2(points.x * (at * 7.0).fract(), points.y * at))],
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let started = Instant::now();
        let mut output = egui.run_ui(input, |ui| overlay.ui(ui));
        layout += started.elapsed();
        let started = Instant::now();
        let shapes = egui.tessellate(output.shapes, output.pixels_per_point);
        tessellate += started.elapsed();
        raster.update_textures(&mut output.textures_delta);
        let started = Instant::now();
        let fingerprint = Raster::fingerprint(&shapes, output.pixels_per_point);
        if std::mem::replace(&mut last, fingerprint) != fingerprint {
            painted += 1;
            let mut canvas = Canvas { pixels: &mut moved, width, height };
            raster.paint(&mut canvas, &shapes, output.pixels_per_point, Color32::BLACK);
        }
        paint += started.elapsed();
        raster.free_textures(&mut output.textures_delta);
    }
    println!("{name}: painted {painted}/{frames}, per frame layout {:?}, tessellate {:?}, paint {:?}", layout / frames, tessellate / frames, paint / frames);

    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
}
