//! Unpacks the bundled fonts (WOFF2, as the browser and Bunni take them) into the plain form the text code reads.

use std::path::{Path, PathBuf};

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let discord = here.join("../app/Resources/Discord");
    unpack(&discord.join("NotoSans-Latin.woff2"), &out.join("noto.ttf"));
    unpack(
        &here.join("assets/inter/inter-latin-opsz-normal.woff2"),
        &out.join("inter.ttf"),
    );
}

fn unpack(from: &Path, to: &Path) {
    println!("cargo:rerun-if-changed={}", from.display());
    let packed = std::fs::read(from).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
    let font = wuff::decompress_woff2(&packed)
        .unwrap_or_else(|error| panic!("{}: {error:?}", from.display()));
    std::fs::write(to, font).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
}
