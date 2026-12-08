//! `cc-telemetryw`: the same program without a console window (Windows GUI
//! subsystem), for the logon task and background runs.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(cc_telemetry::cli::main(args));
}
