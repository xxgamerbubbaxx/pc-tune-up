// Links the icon, version details and admin manifest (made by build.sh)
fn main() {
    let file = format!("{}/out/app-{}.o", env!("CARGO_MANIFEST_DIR"), if std::env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "x86" { "i686" } else { "x86_64" });
    println!("cargo:rerun-if-changed={file}");
    // Not there yet on a first `cargo check`, which does not need it
    if std::path::Path::new(&file).exists() { println!("cargo:rustc-link-arg-bins={file}"); }
}
