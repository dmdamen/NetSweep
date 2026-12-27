use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match netsweep::cli(&args, &netsweep::host::Host) {
        Ok(output) => {
            // A closed pipe (`netsweep | head`) is not worth an error.
            let _ = std::io::Write::write_all(&mut std::io::stdout(), output.as_bytes());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("netsweep: {error}");
            ExitCode::FAILURE
        }
    }
}
