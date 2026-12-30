//! Embeds `macos/Info.plist` into the macOS app binary so microphone and speech-recognition
//! permission prompts work when the binary runs outside an app bundle (`cargo run`).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=macos/Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let plist = std::path::Path::new(&manifest_dir).join("macos/Info.plist");
    println!(
        "cargo:rustc-link-arg-bin=aagedal-photo-agent=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}
