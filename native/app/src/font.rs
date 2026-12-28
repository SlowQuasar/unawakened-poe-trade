//! Malgun Gothic is 13 MB. Mapping it lets Windows share and drop the pages instead of holding a private copy.

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;

use egui::{Context, FontData, FontDefinitions, FontFamily, FontId};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::*;

fn map_file(path: &str) -> Option<&'static [u8]> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len() as usize;
    unsafe {
        let mapping = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).ok()?;
        // Never unmapped: the font is used until the process ends.
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        (!view.Value.is_null()).then(|| std::slice::from_raw_parts(view.Value as *const u8, len))
    }
}

/// For names and prices.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn install(ctx: &Context) {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let Some(bytes) = map_file(&format!("{root}\\Fonts\\malgun.ttf")) else {
        eprintln!("Malgun Gothic not found: Korean text will not show");
        return;
    };
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert("malgun".into(), Arc::new(FontData::from_static(bytes)));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, vec!["malgun".into()]);
    }
    let mut bold = vec!["malgun".to_owned()];
    if let Some(bytes) = map_file(&format!("{root}\\Fonts\\malgunbd.ttf")) {
        fonts.font_data.insert("malgunbd".into(), Arc::new(FontData::from_static(bytes)));
        bold.insert(0, "malgunbd".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
}
