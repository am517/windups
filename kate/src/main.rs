//! Kate's command line: help, version, and archive (JPEG → JPEG XL, lossless, via local cjxl).
fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("kate", env!("CARGO_PKG_VERSION"));
    windups::base::diagnostics::exit(kate::cli::main(&args));
}
