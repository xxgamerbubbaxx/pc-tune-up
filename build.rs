// Links the icon, version details and admin manifest (made by build.sh)
fn main() {
    println!("cargo:rerun-if-changed=out/app.o");
    println!("cargo:rustc-link-arg-bins={}/out/app.o", env!("CARGO_MANIFEST_DIR"));
}
