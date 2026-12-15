//! `mousex-linux`: command line front end for mousex-core.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::{ArgAction, Parser, Subcommand};
use mousex_core::actions::{self, BuildRequest, Dirs};
use mousex_core::apply::{self, Desktop, Target};
use mousex_core::convert::{DEFAULT_SIZES, Options};
use mousex_core::{Catalog, PointerData, Skin, limits, paths};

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
    /// List the skins you own.
    List {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Convert a skin and install it as a cursor theme (without applying it).
    Convert(ConvertArgs),
    /// Convert a skin and make it your cursor (rebuilds the theme; takes milliseconds).
    Apply {
        #[command(flatten)]
        convert: ConvertArgs,
        /// Cursor size to use.
        #[arg(long, default_value_t = 24)]
        size: u32,
    },
    /// Restore the cursor settings you had before the first `apply`.
    Reset,
    /// Show a skin's variants, states and pointer types.
    Info {
        /// Workshop id, name, or a path to a .curskin file.
        skin: String,
    },
}

#[derive(clap::Args)]
struct ConvertArgs {
    /// Workshop id or name (see `list`).
    skin: String,
    /// Variant name or index.
    #[arg(long)]
    variant: Option<String>,
    /// Cursor sizes to generate, comma separated.
    #[arg(long, value_delimiter = ',', default_values_t = DEFAULT_SIZES.to_vec())]
    sizes: Vec<u32>,
    /// Most frames per cursor; longer animations are thinned out.
    #[arg(long, default_value_t = limits::MAX_FRAMES)]
    max_frames: usize,
    /// Apply the skin's own scale factors (can make cursors much larger).
    #[arg(long)]
    respect_skin_scale: bool,
}

impl ConvertArgs {
    fn request(&self) -> BuildRequest {
        BuildRequest {
            variant: self.variant.clone(),
            options: Options {
                sizes: self.sizes.clone(),
                max_frames: self.max_frames,
                respect_skin_scale: self.respect_skin_scale,
            },
        }
    }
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
        Cmd::List { json } => print(&list(&catalog()?, json)),
        Cmd::Convert(args) => print(&convert(&args)?),
        Cmd::Apply { convert, size } => print(&apply(&convert, size)?),
        Cmd::Reset => print(&notes(apply::reset(
            &target()?,
            &apply::System,
            Desktop::detect(),
        )?)),
        Cmd::Info { skin } => print(&info(&load_skin(&skin)?)),
    }
    Ok(())
}

fn catalog() -> Result<Catalog> {
    Ok(Catalog::discover(&paths::home_dir()?)?)
}

/// A `<skin>` argument that names an existing .curskin file is read directly;
/// anything else is looked up in the catalog.
fn load_skin(query: &str) -> Result<Skin> {
    let path = PathBuf::from(query);
    if path.extension().is_some_and(|e| e == "curskin") && path.is_file() {
        return Ok(Skin::load(&path)?);
    }
    Ok(catalog()?.find(query)?.load()?)
}

fn convert(args: &ConvertArgs) -> Result<String> {
    Ok(build(args)?.0)
}

/// Convert and install; returns the printed report and the theme slug.
fn build(args: &ConvertArgs) -> Result<(String, String)> {
    let catalog = catalog()?;
    let entry = catalog.find(&args.skin)?;
    let report = actions::build(&Dirs::from_env()?, entry, &args.request())?;
    let mut o = notes(report.notes);
    let _ = writeln!(
        o,
        "Installed \"{}\" as {} ({})",
        report.installed.title,
        report.installed.slug,
        report.path.display()
    );
    Ok((o, report.installed.slug))
}

fn target() -> Result<Target> {
    let dirs = Dirs::from_env()?;
    Ok(Target {
        home: paths::home_dir()?,
        icons: dirs.icons,
        state: dirs.state,
    })
}

fn apply(args: &ConvertArgs, size: u32) -> Result<String> {
    let (mut o, slug) = build(args)?;
    let n = apply::apply(&target()?, &apply::System, Desktop::detect(), &slug, size)?;
    o.push_str(&notes(n));
    let _ = writeln!(o, "Applied {slug} at size {size}.");
    Ok(o)
}

fn notes(notes: Vec<String>) -> String {
    notes.iter().map(|n| format!("note: {n}\n")).collect()
}

fn list(catalog: &Catalog, json: bool) -> String {
    let mut o = String::new();
    if json {
        let items: Vec<_> = catalog
            .entries
            .iter()
            .map(|e| serde_json::json!({ "id": e.id.to_string(), "name": e.display_name() }))
            .collect();
        let _ = writeln!(o, "{}", serde_json::Value::Array(items));
        return o;
    }
    if catalog.entries.is_empty() {
        o.push_str("No skins found. Subscribe to skins on the Steam Workshop.\n");
    }
    for e in &catalog.entries {
        let _ = writeln!(o, "{:<14} {}", e.id, e.display_name());
    }
    o
}

/// Write command output in one go. A closed pipe (`| head`) is not an error.
fn print(text: &str) {
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush())
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!("error writing output: {e}");
        std::process::exit(1);
    }
}

fn info(skin: &Skin) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "{}", skin.name);
    if !skin.author.is_empty() {
        let _ = writeln!(o, "  author:        {}", skin.author);
    }
    let _ = writeln!(o, "  locked:        {}", skin.locked);
    let _ = writeln!(o, "  anti-aliasing: {}", skin.anti_aliasing);
    let _ = writeln!(o, "  global scale:  {}", skin.global_scale);
    for (i, v) in skin.variants.iter().enumerate() {
        let _ = writeln!(o, "  variant {i}: {} ({} states)", v.name, v.pointers.len());
        for (state, p) in &v.pointers {
            let extra = match &p.data {
                PointerData::Composite(layers) => format!(" ({} layers)", layers.len()),
                PointerData::Reactive(r) => match &r.idle_loop {
                    Some(idle) => format!(" (idle: {})", idle.data.kind()),
                    None => " (no idle loop)".into(),
                },
                _ => String::new(),
            };
            let _ = writeln!(
                o,
                "    {:<16} {}{extra}  hotspot ({:.2}, {:.2})",
                state.key(),
                p.data.kind(),
                p.hotspot.0,
                p.hotspot.1
            );
        }
    }
    o
}
