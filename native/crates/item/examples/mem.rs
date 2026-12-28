use std::{path::PathBuf, time::Instant};
fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("usage: mem <data-dir>"));
    let start = Instant::now();
    let data = item::GameData::load(&dir)?;
    println!(
        "Loaded in {:?}, approximate retained heap {} bytes",
        start.elapsed(),
        data.heap_bytes()
    );
    Ok(())
}
