//! The data files of one game and language, on disk or inside the program.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};

pub(crate) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}
pub(crate) type Reader = BufReader<Box<dyn ReadSeek>>;

#[derive(Clone)]
pub(crate) enum Text {
    File(PathBuf),
    Embedded(&'static [u8]),
}

impl Text {
    pub fn open(&self) -> io::Result<Reader> {
        let reader: Box<dyn ReadSeek> = match self {
            Self::File(path) => Box::new(File::open(path)?),
            Self::Embedded(data) => Box::new(Cursor::new(*data)),
        };
        Ok(BufReader::new(reader))
    }
}

pub struct DataSet {
    pub(crate) items: Text,
    pub(crate) stats: Text,
    pub(crate) strings: Text,
}

impl DataSet {
    pub fn folder(folder: &Path) -> Self {
        let file = |name| Text::File(folder.join(name));
        Self { items: file("items.ndjson"), stats: file("stats.ndjson"), strings: file("client_strings.js") }
    }

    pub fn embedded(items: &'static [u8], stats: &'static [u8], strings: &'static [u8]) -> Self {
        Self { items: Text::Embedded(items), stats: Text::Embedded(stats), strings: Text::Embedded(strings) }
    }

    /// Every modifier a map or waystone can have, with "#" for the numbers.
    pub fn map_modifiers(&self) -> io::Result<Vec<String>> {
        let mut found = Vec::new();
        for line in self.stats.open()?.lines() {
            let line = line?;
            // Reading the few rows that matter is much faster than reading all.
            if !line.contains("AreaMods\"") {
                continue;
            }
            let row: serde_json::Value = serde_json::from_str(&line)?;
            for stat in crate::stats::stats(&row) {
                if ["fromAreaMods", "fromUberAreaMods"].iter().any(|key| !matches!(&stat[*key], serde_json::Value::Null | serde_json::Value::Bool(false))) {
                    found.extend(crate::stats::matchers(stat).filter_map(|m| m["string"].as_str()).map(String::from));
                }
            }
        }
        found.sort();
        found.dedup();
        Ok(found)
    }
}
