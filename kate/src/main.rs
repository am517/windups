//! Kate's command line: help, version, and archive (JPEG → JPEG XL, lossless, via local cjxl).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(kate::cli::main(&args));
}
