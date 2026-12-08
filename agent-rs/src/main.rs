//! `cc-telemetry`. See `cli.rs` for the commands.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(cc_telemetry::cli::main(args));
}
