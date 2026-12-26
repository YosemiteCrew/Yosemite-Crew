use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let bytes = serde_json::from_reader(io::stdin().lock()).and_then(yc_docs_search::build_index);
    let Ok(index) = bytes else {
        eprintln!("Could not index documentation. Expected a JSON array of pages.");
        return ExitCode::FAILURE;
    };
    let mut output = io::stdout().lock();
    if output
        .write_all(&index)
        .and_then(|_| output.flush())
        .is_err()
    {
        eprintln!("Could not write the search index.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
