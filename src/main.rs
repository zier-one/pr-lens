use prlens::{cli::Cli, logging, Result};

fn main() -> Result<()> {
    let cli = Cli::parse();
    logging::init(cli.verbose, cli.log_file.as_deref())?;
    prlens::cli::run(cli)
}

