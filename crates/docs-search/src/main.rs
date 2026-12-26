use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let Ok(pages) = serde_json::from_reader(io::stdin().lock()) else {
        eprintln!("Could not index documentation. Expected a JSON array of pages.");
        return ExitCode::FAILURE;
    };
    let mut output = io::BufWriter::new(io::stdout().lock());
    if yc_docs_search::write_index(pages, &mut output).is_err() || output.flush().is_err() {
        eprintln!("Could not write the search index.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
