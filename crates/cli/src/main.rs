//! `mousex-linux`: command line front end for mousex-core.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use clap::{ArgAction, Parser, Subcommand};
use mousex_core::actions::{self, BuildRequest, Dirs};
use mousex_core::apply::{self, Desktop, Target};
use mousex_core::convert::{DEFAULT_SIZES, Options, SPEED_RANGE};
use mousex_core::niri::Niri;
use mousex_core::state::State;
use mousex_core::{Catalog, PointerData, Skin, limits, paths};

/// Use your Mouse X cursor skins on Linux (unofficial).
#[derive(Parser)]
#[command(version, about, propagate_version = true)]
struct Cli {
    /// More output (-v info, -vv debug). RUST_LOG overrides this.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    verbose: u8,

    /// Never use the network (Workshop titles come from the cache only).
    #[arg(long, global = true)]
    offline: bool,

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
        /// Cursor size to use (added to the generated sizes if needed).
        #[arg(long, default_value_t = 24)]
        size: u32,
    },
    /// Restore the cursor settings you had before the first `apply`.
    Reset,
    /// Rebuild installed themes whose Workshop skin was updated.
    Sync,
    /// Delete installed themes.
    Remove {
        /// Skin id or theme name; omit with --all.
        #[arg(required_unless_present = "all")]
        skin: Option<String>,
        /// Remove every theme this tool installed.
        #[arg(long, conflicts_with = "skin")]
        all: bool,
    },
    /// Check your setup and explain what each part is doing (changes nothing).
    Doctor,
    /// Print shell completions, e.g. `mousex-linux completions zsh > _mousex-linux`.
    Completions { shell: clap_complete::Shell },
    /// Opt-in niri config integration (never done implicitly).
    #[command(subcommand)]
    Niri(NiriCmd),
    /// Personal cursor themes (the Custom shelf).
    #[command(subcommand)]
    Custom(CustomCmd),
    /// Show a skin's variants, states and pointer types.
    Info {
        /// Workshop id, name, or a path to a .curskin file.
        skin: String,
    },
}

#[derive(Subcommand)]
enum NiriCmd {
    /// Print the cursor block for the active theme, to paste yourself.
    Show,
    /// Add `include "mousex.kdl"` to config.kdl (backed up and validated first).
    Apply {
        /// Do not ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
    /// List config.kdl backups, newest first.
    Backups,
    /// Remove our include line, or restore a named backup.
    Restore {
        /// Backup name from `niri backups`.
        backup: Option<String>,
    },
}

#[derive(Subcommand)]
enum CustomCmd {
    /// List your personal cursor themes.
    List,
    /// Add cursor themes from a folder or a .tar.gz/.tar.xz/.tar.bz2/.zip download.
    Add {
        /// Theme folder or archive.
        path: PathBuf,
    },
    /// Make a personal theme your cursor (`reset` takes it off).
    Apply {
        /// Theme name as shown by `custom list`.
        name: String,
        /// Cursor size; the theme's closest size is used.
        #[arg(long, default_value_t = 24)]
        size: u32,
    },
    /// Delete a personal cursor theme.
    Remove {
        /// Theme name as shown by `custom list`.
        name: String,
    },
}

#[derive(clap::Args, Clone)]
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
    /// Animation speed: 0.5 plays at half speed, 2 at double (0.25 to 4).
    #[arg(long, default_value_t = 1.0, value_parser = parse_speed)]
    speed: f32,
}

fn parse_speed(s: &str) -> std::result::Result<f32, String> {
    let v: f32 = s.parse().map_err(|_| format!("{s:?} is not a number"))?;
    if SPEED_RANGE.contains(&v) {
        Ok(v)
    } else {
        Err(format!(
            "must be between {} and {}",
            SPEED_RANGE.start(),
            SPEED_RANGE.end()
        ))
    }
}

impl ConvertArgs {
    fn request(&self) -> BuildRequest {
        BuildRequest {
            variant: self.variant.clone(),
            options: Options {
                sizes: self.sizes.clone(),
                max_frames: self.max_frames,
                respect_skin_scale: self.respect_skin_scale,
                speed: self.speed,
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
    let offline = cli.offline || std::env::var_os("MOUSEX_OFFLINE").is_some_and(|v| v == "1");
    OFFLINE.store(offline, Ordering::Relaxed);
    match cli.cmd {
        Cmd::List { json } => print(&list(&catalog()?, json)),
        Cmd::Convert(args) => print(&convert(&args)?),
        Cmd::Apply { convert, size } => print(&apply(&convert, size)?),
        Cmd::Reset => print(&notes(apply::reset(
            &target()?,
            &apply::System,
            Desktop::detect(),
        )?)),
        Cmd::Sync => print(&sync()?),
        Cmd::Remove { skin, all: _ } => {
            let removed = actions::remove(&Dirs::from_env()?, skin.as_deref())?;
            print(
                &removed
                    .iter()
                    .map(|s| format!("Removed {s}\n"))
                    .collect::<String>(),
            );
        }
        Cmd::Doctor => print(&doctor()?),
        Cmd::Completions { shell } => {
            use clap::CommandFactory;
            let mut out = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "mousex-linux", &mut out);
            print(&String::from_utf8_lossy(&out));
        }
        Cmd::Niri(cmd) => print(&niri(cmd)?),
        Cmd::Custom(cmd) => print(&custom(cmd)?),
        Cmd::Info { skin } => print(&info(&load_skin(&skin)?)),
    }
    Ok(())
}

/// Set once from `--offline` or `MOUSEX_OFFLINE=1`.
static OFFLINE: AtomicBool = AtomicBool::new(false);

fn catalog() -> Result<Catalog> {
    let mut c = Catalog::discover(&paths::home_dir()?)?;
    c.load_titles(&paths::cache_dir()?, !OFFLINE.load(Ordering::Relaxed));
    Ok(c)
}

/// A `<skin>` argument that names an existing .curskin file is read directly;
/// anything else is looked up in the catalog. Either way Mouse X must be
/// installed (the catalog checks it first), so a loose file is no way around it.
fn load_skin(query: &str) -> Result<Skin> {
    let catalog = catalog()?;
    let path = PathBuf::from(query);
    if path.extension().is_some_and(|e| e == "curskin") && path.is_file() {
        return Ok(Skin::load(&path)?);
    }
    Ok(catalog.find(query)?.load()?)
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
    Ok(Target::from_env()?)
}

fn niri(cmd: NiriCmd) -> Result<String> {
    let dirs = Dirs::from_env()?;
    let niri = Niri::locate(&paths::home_dir()?, &dirs.state)?;
    let active = || -> Result<apply::Applied> {
        State::load(&dirs.state)?.applied.ok_or_else(|| {
            anyhow::anyhow!("nothing applied yet; run `mousex-linux apply <skin>` first")
        })
    };
    Ok(match cmd {
        NiriCmd::Show => {
            let a = active()?;
            mousex_core::niri::snippet(&a.slug, a.size)
        }
        NiriCmd::Apply { yes } => {
            let a = active()?;
            if let Some(lines) = niri.planned_change()? {
                eprintln!(
                    "This appends to {}:\n\n{lines}\n\nand writes {} (a backup is made first).",
                    niri.config.display(),
                    niri.our_file().display()
                );
                if !yes && !confirm("Continue?")? {
                    return Ok("Cancelled, nothing changed.\n".into());
                }
            }
            notes(niri.enable(&apply::System, &a.slug, a.size)?)
        }
        NiriCmd::Backups => {
            let list = niri.list_backups();
            if list.is_empty() {
                "No backups.\n".into()
            } else {
                list.iter().map(|b| format!("{b}\n")).collect()
            }
        }
        NiriCmd::Restore { backup } => notes(niri.restore(&apply::System, backup.as_deref())?),
    })
}

fn custom(cmd: CustomCmd) -> Result<String> {
    use mousex_core::custom;
    let icons = paths::icons_dir()?;
    let line = |c: &custom::Custom| {
        let sizes: Vec<String> = c.sizes.iter().map(u32::to_string).collect();
        format!("{:<40} {} ({} px)\n", c.slug, c.title, sizes.join(", "))
    };
    Ok(match cmd {
        CustomCmd::List => {
            let all = custom::list(&icons);
            if all.is_empty() {
                "No personal themes. Add one with `mousex-linux custom add <folder or archive>`.\n"
                    .into()
            } else {
                all.iter().map(line).collect()
            }
        }
        CustomCmd::Add { path } => {
            let added = custom::add(&icons, &path)?;
            let mut out = String::from("Added:\n");
            for c in &added {
                out += &line(c);
            }
            out += "Wear one with `mousex-linux custom apply <name>`.\n";
            out
        }
        CustomCmd::Apply { name, size } => {
            if !(8..=255).contains(&size) {
                anyhow::bail!("--size must be between 8 and 255 (niri's limit)");
            }
            let slug = custom_slug(&name);
            if !custom::list(&icons).iter().any(|c| c.slug == slug) {
                anyhow::bail!("no personal theme {slug}; see `mousex-linux custom list`");
            }
            let n = apply::apply(&target()?, &apply::System, Desktop::detect(), &slug, size)?;
            let mut o = notes(n);
            let _ = writeln!(o, "Applied {slug} at size {size}.");
            o
        }
        CustomCmd::Remove { name } => {
            let slug = custom_slug(&name);
            let dirs = Dirs::from_env()?;
            if State::load(&dirs.state)?
                .applied
                .is_some_and(|a| a.slug == slug)
            {
                anyhow::bail!("{slug} is your cursor right now; run `mousex-linux reset` first");
            }
            custom::remove(&icons, &slug)?;
            format!("Removed {slug}.\n")
        }
    })
}

/// `revenant` or `mousex-custom-revenant` -> `mousex-custom-revenant`.
fn custom_slug(name: &str) -> String {
    use mousex_core::custom::PREFIX;
    if name.starts_with(PREFIX) {
        name.to_string()
    } else {
        format!("{PREFIX}{name}")
    }
}

/// Ask a yes/no question on the terminal; anything but y/yes is "no".
fn confirm(question: &str) -> Result<bool> {
    eprint!("{question} [y/N] ");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn apply(args: &ConvertArgs, size: u32) -> Result<String> {
    if !(8..=255).contains(&size) {
        anyhow::bail!("--size must be between 8 and 255 (niri's limit)");
    }
    let mut args = args.clone();
    if !args.sizes.contains(&size) {
        args.sizes.push(size);
    }
    let (mut o, slug) = build(&args)?;
    let n = apply::apply(&target()?, &apply::System, Desktop::detect(), &slug, size)?;
    o.push_str(&notes(n));
    let _ = writeln!(o, "Applied {slug} at size {size}.");
    Ok(o)
}

fn sync() -> Result<String> {
    use actions::SyncResult;
    let mut o = String::new();
    let results = actions::sync(&Dirs::from_env()?, &catalog()?)?;
    if results.is_empty() {
        o.push_str("No installed themes.\n");
    }
    for (item, r) in results {
        let line = match r {
            SyncResult::UpToDate => "up to date".to_string(),
            SyncResult::Rebuilt(_) => {
                "rebuilt (re-run `apply` if it is your current cursor)".into()
            }
            SyncResult::SourceMissing => "source skin no longer available (unsubscribed?)".into(),
            SyncResult::Failed(e) => format!("failed: {e}"),
        };
        let _ = writeln!(o, "{:<40} {line}", item.slug);
    }
    Ok(o)
}

fn doctor() -> Result<String> {
    use mousex_core::doctor::{self, Status};
    let mut o = String::new();
    for c in doctor::run(&target()?, &apply::System, Desktop::detect()) {
        let mark = match c.status {
            Status::Ok => "ok  ",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
            Status::Info => "    ",
        };
        let _ = writeln!(o, "[{mark}] {:<24} {}", c.label, c.detail);
    }
    Ok(o)
}

fn notes(notes: Vec<String>) -> String {
    notes.iter().map(|n| format!("note: {n}\n")).collect()
}

/// True when a skin can't be converted because Mouse X draws it with code.
/// An unreadable skin is not marked here; `convert` explains that one.
fn drawn_by_code(e: &mousex_core::Entry) -> bool {
    e.read_bytes()
        .ok()
        .and_then(|b| Skin::parse(&b).ok())
        .is_some_and(|s| s.variants.iter().all(|v| v.drawn_by_code()))
}

fn list(catalog: &Catalog, json: bool) -> String {
    let mut o = String::new();
    if json {
        let items: Vec<_> = catalog
            .entries
            .iter()
            .map(|e| {
                serde_json::json!({
                    "id": e.id.to_string(),
                    "name": e.display_name(),
                    "convertible": !drawn_by_code(e),
                })
            })
            .collect();
        let _ = writeln!(o, "{}", serde_json::Value::Array(items));
        return o;
    }
    if catalog.entries.is_empty() {
        o.push_str("No skins found. Subscribe to skins on the Steam Workshop.\n");
    }
    for e in &catalog.entries {
        let note = if drawn_by_code(e) {
            "  (procedural, can't convert)"
        } else {
            ""
        };
        let _ = writeln!(o, "{:<14} {}{note}", e.id, e.display_name());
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
