//! Print query number (1-based) and each matching descriptor, separated by a tab.
use dexsql_android::{scan, Options};
use std::{env, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("Usage: query <apk-or-dex> <SELECT> [SELECT ...]");
        return ExitCode::FAILURE;
    }
    let statements: Vec<_> = args[1..].iter().map(String::as_str).collect();
    match scan(&[PathBuf::from(&args[0])], &statements, Options::default()) {
        Ok(groups) => {
            for (index, group) in groups.iter().enumerate() {
                for desc in group {
                    println!("{}\t{desc}", index + 1);
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
