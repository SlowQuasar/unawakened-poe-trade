use std::path::Path;

const ICON: &str = "../../main/build/icons/icon.ico";

/// One entry of a .res file, the format the linker takes. Kinds and names are numbers.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [0xffff, kind, 0xffff, name] {
        out.extend(number.to_le_bytes());
    }
    // Data version, memory flags, language, version and characteristics.
    out.extend([0; 4]);
    out.extend(0x1010u16.to_le_bytes());
    out.extend([0; 10]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// The program's icon as resource 1, without needing the resource compiler of the Windows SDK.
fn icon(ico: &[u8]) -> Vec<u8> {
    const ICON: u16 = 3;
    const GROUP_ICON: u16 = 14;
    let mut out = Vec::new();
    resource(&mut out, 0, 0, &[]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    for (id, entry) in (1..=count).zip(ico[6..].as_chunks::<16>().0) {
        let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        resource(&mut out, ICON, id, &ico[number(12)..][..number(8)]);
        // The same entry, but it names a resource instead of a place in the file.
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resource(&mut out, GROUP_ICON, 1, &group);
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    let file = Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&file, icon(&std::fs::read(ICON).unwrap())).unwrap();
    println!("cargo:rustc-link-arg-bins={}", file.display());
    if std::env::var_os("CARGO_FEATURE_ADMIN").is_some() {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");
    }
}
