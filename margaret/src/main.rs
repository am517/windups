fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("margaret", env!("CARGO_PKG_VERSION"));
    windups::base::diagnostics::exit(windups::base::help::stub_main(
        env!("CARGO_PKG_VERSION"),
        margaret::PROFILE,
        &args,
    ));
}
