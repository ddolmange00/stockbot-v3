//! `stock-research`: one research run of preregistered trials, and its
//! restore (`stock_host::research_run`, `plan/MEA.md` MEA-15 §1·§7 stage 1).
//!
//! ```text
//! stock-research run <request.json> <out-dir>       the out-dir must not exist
//! stock-research restore <out-dir> <fresh-dir>      the fresh-dir must not exist
//! ```
//!
//! Offline: no broker, no pipe, no supervisor; the lake and the request's
//! files are read only, and everything written is below the two directories.
//! The manifest (`run`) or the restore report is printed as JSON.
//!
//! | exit | meaning |
//! |---|---|
//! | 0 | every trial `SUCCEEDED` (`run`) / every capsule reproduced (`restore`) |
//! | 2 | usage |
//! | 3 | the run was carried out and a trial did not succeed (the manifest says why) |
//! | 4 | the request was refused or the run could not be carried out |
//! | 5 | `INPUTS_MOVED`: an unpinned input moved since the run (`restore`) |
//! | 6 | `NOT_REPRODUCED` (`restore`) |

use std::path::Path;
use std::process::ExitCode;

use stock_host::research_run::{self, ResearchRunError};

const USAGE: &str = "usage: stock-research run <request.json> <out-dir>\n       \
                     stock-research restore <out-dir> <fresh-dir>";

fn failed(error: &ResearchRunError) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(match error {
        ResearchRunError::InputsMoved(_) => 5,
        ResearchRunError::NotReproduced(_) => 6,
        _ => 4,
    })
}

fn print(value: &impl serde::Serialize) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("the report does not serialize: {error}"),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, request, out] if command == "run" => {
            match research_run::run(Path::new(request), Path::new(out)) {
                Ok(manifest) => {
                    print(&manifest);
                    if manifest
                        .trials
                        .iter()
                        .all(|trial| trial.status == "SUCCEEDED")
                    {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(3)
                    }
                }
                Err(error) => failed(&error),
            }
        }
        [command, out, fresh] if command == "restore" => {
            match research_run::restore(Path::new(out), Path::new(fresh)) {
                Ok(report) => {
                    print(&report);
                    ExitCode::SUCCESS
                }
                Err(error) => failed(&error),
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
