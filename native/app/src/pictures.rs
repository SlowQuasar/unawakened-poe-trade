//! The pictures of uniques, for the choice of an unidentified one. They come from the server that the
//! trade site takes them from, like in the Electron version, and only while there is something to choose.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use core_types::Game;
use egui::{Color32, ColorImage, Context};

const SERVER: &str = "https://web.poecdn.com/gen/image/";
/// The longer side, in pixels. Enough for the largest size of the window.
const SIDE: usize = 96;
const KEPT: usize = 64;
/// When to try again after a picture did not come.
const RETRY: Duration = Duration::from_secs(60);

/// By address, with the time it was asked for. None: not here yet.
type Cache = HashMap<&'static str, (Instant, Option<Arc<ColorImage>>)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

/// Made by tools/unique-icons.py. Old uniques have none.
pub fn address(game: Game, unique: &str) -> Option<&'static str> {
    let list = match game {
        Game::Poe1 => include_str!("../../data/poe1/unique-icons.tsv"),
        Game::Poe2 => include_str!("../../data/poe2/unique-icons.tsv"),
    };
    list.lines().find_map(|line| line.split_once('\t').filter(|(name, _)| *name == unique).map(|(_, address)| address))
}

pub fn get(address: &str) -> Option<Arc<ColorImage>> {
    CACHE.lock().unwrap().get(address)?.1.clone()
}

/// Fetches what is not here and not on its way. Draws again with every picture that arrives.
pub fn fetch(ctx: &Context, addresses: impl Iterator<Item = &'static str>) {
    let missing: Vec<_> = {
        let mut cache = CACHE.lock().unwrap();
        let missing = |address: &&str| cache.get(address).is_none_or(|(asked, picture)| picture.is_none() && asked.elapsed() > RETRY);
        let missing: Vec<_> = addresses.filter(missing).collect();
        if !missing.is_empty() && cache.len() + missing.len() > KEPT {
            cache.retain(|_, (_, picture)| picture.is_none());
        }
        cache.extend(missing.iter().map(|address| (*address, (Instant::now(), None))));
        missing
    };
    if missing.is_empty() || cfg!(test) {
        return;
    }
    let queue = Arc::new(Mutex::new(missing.into_iter()));
    for _ in 0..4 {
        let (queue, ctx) = (queue.clone(), ctx.clone());
        std::thread::spawn(move || {
            loop {
                let Some(address) = queue.lock().unwrap().next() else { break };
                match load(address) {
                    Ok(picture) => put(address, picture),
                    Err(error) => eprintln!("no picture: {error}"),
                }
                ctx.request_repaint();
            }
        });
    }
}

pub fn put(address: &'static str, picture: ColorImage) {
    CACHE.lock().unwrap().insert(address, (Instant::now(), Some(Arc::new(picture))));
}

pub fn load(address: &str) -> Result<ColorImage, String> {
    let data = trade::download(&format!("{SERVER}{address}"), 1 << 20).map_err(|error| error.to_string())?;
    decode(&data).ok_or_else(|| "not a picture".into())
}

fn decode(data: &[u8]) -> Option<ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size().filter(|size| *size <= 16 << 20)?];
    let info = reader.next_frame(&mut pixels).ok()?;
    let size = [info.width as usize, info.height as usize];
    let pixels = &pixels[..info.buffer_size()];
    let image = match info.color_type {
        png::ColorType::Rgba => ColorImage::from_rgba_unmultiplied(size, pixels),
        png::ColorType::GrayscaleAlpha => {
            let pixels: Vec<u8> = pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
            ColorImage::from_rgba_unmultiplied(size, &pixels)
        }
        _ => return None,
    };
    Some(shrink(&image, SIDE))
}

/// Every new pixel is the mean of the old ones it covers, because simply skipping some looks jagged.
fn shrink(image: &ColorImage, side: usize) -> ColorImage {
    let [width, height] = image.resolution();
    let long = width.max(height);
    if long <= side {
        return image.clone();
    }
    let size = [(width * side / long).max(1), (height * side / long).max(1)];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let part = |at: usize, new: usize, old: usize| at * old / new..((at + 1) * old).div_ceil(new);
            let (columns, rows) = (part(x, size[0], width), part(y, size[1], height));
            let count = (columns.len() * rows.len()) as u32;
            let mut sum = [0u32; 4];
            for row in rows {
                for pixel in &image.pixels()[row * width + columns.start..row * width + columns.end] {
                    sum.iter_mut().zip(pixel.to_array()).for_each(|(sum, part)| *sum += u32::from(part));
                }
            }
            let [r, g, b, a] = sum.map(|sum| (sum / count) as u8);
            pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new(size, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_pictures_of_uniques() {
        for (game, unique) in [(Game::Poe2, "Dream Fragments"), (Game::Poe2, "Polcirkeln"), (Game::Poe1, "Abberath's Hooves")] {
            assert!(address(game, unique).is_some_and(|address| address.ends_with(".png")), "{unique}");
        }
        assert_eq!(address(Game::Poe2, "Abberath"), None);
    }

    #[test]
    fn shrinks_evenly() {
        let image = ColorImage::new([4, 2], [Color32::WHITE, Color32::BLACK].repeat(4));
        let small = shrink(&image, 2);
        assert_eq!((small.resolution(), small.pixels()), ([2, 1], &[Color32::from_rgb(127, 127, 127); 2][..]));
        assert_eq!(shrink(&image, 4).resolution(), [4, 2]);
        assert!(decode(b"<html>").is_none());
    }

    #[test]
    #[ignore = "live requests to web.poecdn.com"]
    fn live() {
        for (game, unique) in [(Game::Poe2, "Dream Fragments"), (Game::Poe2, "Polcirkeln"), (Game::Poe2, "Agnar"), (Game::Poe1, "Abberath's Hooves")] {
            let picture = load(address(game, unique).unwrap()).unwrap();
            let visible = picture.pixels().iter().filter(|pixel| pixel.a() > 128).count();
            println!("{unique}: {:?}, {visible} visible", picture.resolution());
            assert!(visible > 200);
        }
    }
}
