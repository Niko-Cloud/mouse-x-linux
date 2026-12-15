//! `mousex-linux`: command line front end for mousex-core.

use anyhow::Result;
use clap::{ArgAction, Parser, Subcommand};

/// Use your Mouse X cursor skins on Linux (unofficial).
#[derive(Parser)]
#[command(version, about, propagate_version = true)]
struct Cli {
    /// More output (-v info, -vv debug). RUST_LOG overrides this.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    verbose: u8,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the version and exit (placeholder until real commands land).
    Version,
}

fn init_logging(verbose: u8) {
    use tracing_subscriber::EnvFilter;
    let default = match verbose {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .without_time()
        .init();
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    init_logging(cli.verbose);
    match cli.cmd {
        Cmd::Version => println!("mousex-linux {}", env!("CARGO_PKG_VERSION")),
    }
    Ok(())
}
