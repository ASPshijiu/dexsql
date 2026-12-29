//! Desktop SQL console. The remaining arguments bind positional placeholders as text.
use dexsql_android::{select, Options};
use std::{env, path::PathBuf, process::ExitCode};
fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("Usage: sql <apk-or-dex> <SQL> [parameter ...]");
        return ExitCode::FAILURE;
    }
    let params: Vec<_> = args[2..].iter().map(String::as_str).collect();
    match select(
        &[PathBuf::from(&args[0])],
        &args[1],
        &params,
        Options::default(),
    ) {
        Ok(result) => {
            println!("{}", result.columns.join("\t"));
            for row in result.rows {
                let fields: Vec<_> = row
                    .into_iter()
                    .map(|v| match v {
                        Some(s) => s
                            .replace('\\', "\\\\")
                            .replace('\t', "\\t")
                            .replace('\n', "\\n")
                            .replace('\r', "\\r"),
                        None => "\\N".to_owned(),
                    })
                    .collect();
                println!("{}", fields.join("\t"));
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
