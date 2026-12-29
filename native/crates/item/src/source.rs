//! The data files of one game and language, on disk or inside the program.

use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek};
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
}
