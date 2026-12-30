//! Embeds the icon, the version and the manifest of a program. Shared by the build scripts, which take it in with
//! `#[path]`. Written out here so that building needs no third-party tool.
use std::{env::var, path::PathBuf, process::Command};

/// What differs from program to program.
pub struct Program {
    /// Both lie beside the build script.
    pub manifest: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub internal_name: &'static str,
    pub file_name: &'static str,
    pub product_name: &'static str,
    /// The environment variable with the version, of three or four parts.
    pub version: &'static str,
}

/// To be called by the build script. Does nothing but ask to be run again when the target is not Windows.
pub fn embed(program: &Program) {
    println!("cargo:rerun-if-changed={}", program.manifest);
    println!("cargo:rerun-if-changed={}", program.icon);
    println!("cargo:rerun-if-changed=../../tools/resources.rs");
    println!("cargo:rerun-if-env-changed={}", program.version);
    if var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let here = PathBuf::from(var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(var("OUT_DIR").unwrap());
    let manifest = here.join(program.manifest);
    let mut res = resource(0, 0, &[]);
    icon(&mut res, &std::fs::read(here.join(program.icon)).unwrap());
    res.extend(resource(16, 1, &version(program)));

    let file = out.join("app.res");
    let mut args = Vec::new();
    if var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        std::fs::write(&file, res).unwrap();
        args.push(file.display().to_string());
        args.push("/MANIFEST:EMBED".to_owned());
        args.push(format!("/MANIFESTINPUT:{}", manifest.display()));
    } else {
        // For trying things out on Linux, with MinGW and Wine.
        res.extend(resource(24, 1, &std::fs::read(manifest).unwrap()));
        std::fs::write(&file, res).unwrap();
        let object = out.join("app.o");
        let made = Command::new("x86_64-w64-mingw32-windres").args([&file, &PathBuf::from("-o"), &object]).status();
        assert!(made.is_ok_and(|s| s.success()), "windres failed");
        args.push(object.display().to_string());
    }
    for arg in args {
        println!("cargo:rustc-link-arg-bins={arg}");
    }
}

/// One entry of a .res file. They begin with an empty one.
fn resource(kind: u16, id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for word in [0xffff, kind, 0xffff, id, 0, 0, 0, 0x0409, 0, 0, 0, 0u16] {
        out.extend(word.to_le_bytes());
    }
    out.extend(data);
    pad(&mut out);
    out
}

fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

/// The pictures of an .ico file one by one, and then the list of them.
fn icon(res: &mut Vec<u8>, ico: &[u8]) {
    let count = usize::from(ico[4]);
    let mut list = ico[..6].to_vec();
    for (n, entry) in ico[6..].chunks(16).take(count).enumerate() {
        let number = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let id = n as u16 + 1;
        res.extend(resource(3, id, &ico[number(12)..][..number(8)]));
        list.extend(&entry[..12]);
        list.extend(id.to_le_bytes());
    }
    res.extend(resource(14, 1, &list));
}

/// What the properties of the file show.
fn version(program: &Program) -> Vec<u8> {
    let version = var(program.version).unwrap();
    // The fixed part of the resource has 16 bits for each of four parts. A fourth that is not given is 0.
    let mut parts = [0u32; 4];
    for (part, number) in parts.iter_mut().zip(version.split('.')) {
        *part = u32::from(number.parse::<u16>().expect("a part of the version is not a number up to 65535"));
    }
    let (high, low) = (parts[0] << 16 | parts[1], parts[2] << 16 | parts[3]);
    let fixed = [0xfeef_04bd, 0x1_0000, high, low, high, low, 0x3f, 0, 0x4_0004, 1, 0, 0, 0u32];
    let fixed: Vec<u8> = fixed.iter().flat_map(|n| n.to_le_bytes()).collect();
    let text = |name: &str, value: &str| {
        let words: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        block(name, words.len(), 1, &bytes, &[])
    };
    let texts = [
        text("FileDescription", program.description),
        text("FileVersion", &version),
        text("InternalName", program.internal_name),
        text("OriginalFilename", program.file_name),
        text("ProductName", program.product_name),
        text("ProductVersion", &version),
    ];
    let table = block("040404b0", 0, 1, &[], &texts);
    let texts = block("StringFileInfo", 0, 1, &[], &[table]);
    let language = [0x04, 0x04, 0xb0, 0x04];
    let language = block("Translation", language.len(), 0, &language, &[]);
    let languages = block("VarFileInfo", 0, 1, &[], &[language]);
    block("VS_VERSION_INFO", fixed.len(), 0, &fixed, &[texts, languages])
}

fn block(name: &str, length: usize, kind: u16, value: &[u8], inner: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0; 2];
    out.extend((length as u16).to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    pad(&mut out);
    out.extend(value);
    for block in inner {
        pad(&mut out);
        out.extend(block);
    }
    let size = out.len() as u16;
    out[..2].copy_from_slice(&size.to_le_bytes());
    out
}
