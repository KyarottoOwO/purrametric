//! Everything the window hands to another process: plugins, which may crash, virtual microphones,
//! and changes to Windows that need an administrator.

#![windows_subsystem = "windows"]

mod admin;
mod host;
mod rack;
mod route;
mod scan;
mod serve;

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let command = arguments.next().unwrap_or_default();
    let result = match command.to_string_lossy().as_ref() {
        "host" => host::run(),
        "scan" => scan::run(arguments),
        "probe" => scan::probe(arguments),
        "admin" => std::process::exit(admin::run(arguments) as i32),
        _ => Err(anyhow::anyhow!(
            "This program belongs to Purrametric and isn't started by hand."
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem:#}");
            ExitCode::FAILURE
        }
    }
}
