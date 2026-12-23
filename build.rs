fn main() {
    println!("cargo:rustc-link-arg-bins=-Tlinker.ld");
    println!("cargo:rerun-if-changed=linker.ld");
}
