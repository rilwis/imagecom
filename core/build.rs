fn main() {
    println!("cargo:rerun-if-changed=src/jpeg.c");
    let mut c = cc::Build::new();
    c.file("src/jpeg.c");
    c.includes(std::env::split_paths(&std::env::var("DEP_JPEG_INCLUDE").unwrap()));
    c.compile("icjpeg");
}
