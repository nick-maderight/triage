//! CLI entry: `triage serve`, `triage emit` and `triage finding`. README.md documents the
//! flags, the default database path and `TRIAGE_URL`.

mod cards;
mod client;
mod dsh;
mod db;
mod events;
mod metrics;
mod omp;
mod ompsdk;
mod server;
mod tmux;
mod uploads;
mod files;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "triage")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run Plan into on a brief from stdin. Print the executor's reply without opening a card.
    Draft(cards::draft::Args),
    Serve {
        #[arg(long, default_value = "127.0.0.1:7340")]
        listen: std::net::SocketAddr,
        #[arg(long)]
        db: Option<PathBuf>,
        /// tmux session new windows open in [default: triage]
        #[arg(long)]
        session: Option<String>,
        /// Harness for launched sessions
        #[arg(long, value_enum, default_value_t = cards::Engine::Ompsdk)]
        engine: cards::Engine,
        /// model for launched sessions, an omp selector [default: the harness's own]
        #[arg(long)]
        model: Option<String>,
        /// thinking level for launched sessions [default: the harness's own]
        #[arg(long)]
        thinking: Option<String>,
        /// execution model a Plan into launch hands its plan to and an approved plan card
        /// runs on, an omp selector [default: omp's smol role]
        #[arg(long)]
        executor: Option<String>,
        /// Host name the inbox accepts besides loopback, such as a tailnet name; repeatable
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Model the launch sheets show first on their model buttons; repeatable, in order.
        /// A sheet shows only the ones its engine's catalog lists.
        #[arg(long = "top-model", value_name = "SELECTOR")]
        top_models: Vec<String>,
        /// ompsdk socket the ompsdk engine's sessions run through [default: $XDG_RUNTIME_DIR/ompsdk/sock]
        #[arg(long)]
        ompsdk_socket: Option<PathBuf>,
        /// The dsh launcher the dsh engine runs for each phase. It defaults to dsh on PATH.
        #[arg(long, default_value = "dsh")]
        dsh_bin: PathBuf,
        /// Directory holding `models.patch.json`, the Magpie route overlay each dsh phase
        /// starts with. A dsh launch is refused without it.
        #[arg(long)]
        dsh_route_dir: Option<PathBuf>,
        /// Dagu home that holds bin/dagu and config.yaml. Gated cards are answered through it.
        #[arg(long)]
        dagu_home: Option<PathBuf>,
    },
    Emit {
        #[arg(default_value = "-")]
        file: PathBuf,
    },
    Finding {
        #[arg(long)]
        source: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        situation: String,
        #[arg(long, default_value = "")]
        task: String,
        #[arg(long, default_value = "")]
        action: String,
        #[arg(long, default_value = "")]
        result: String,
        #[arg(long = "option")]
        options: Vec<String>,
        #[arg(long = "ref")]
        refs: Vec<String>,
        /// Files the card hands the user to look over, one path per flag.
        #[arg(long = "file")]
        files: Vec<PathBuf>,
        #[arg(long)]
        org_id: Option<String>,
        #[arg(long)]
        cwd: Option<PathBuf>,
        #[arg(long, default_value_t = 2)]
        priority: u8,
        #[arg(long)]
        id: Option<String>,
    },
    /// Run the nightly ompsdk audit against the serving Triage process.
    /// Connects over a private Unix socket beside the database.
    OmpsdkAudit {
        #[arg(long)]
        dry_run: bool,
    },
}

fn main() {
    if let Err(error) = run() {
        eprintln!("triage: {error}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn run() -> Result<(), String> {
    match Cli::parse().command {
        Commands::Draft(args) => cards::draft::run(args),
        Commands::Serve { listen, db, session, engine, model, thinking, executor, allow_hosts, top_models, ompsdk_socket, dsh_bin, dsh_route_dir, dagu_home } => {
            // Validate before opening the DB so a bad flag exits 1 before anything is created.
            // omp's flags and thinking levels are checked by the omp selector family.
            // dsh's selectors are checked against its catalog, the same way a launch checks them.
            if engine == cards::Engine::Dsh {
                let route_dir = dsh_route_dir
                    .as_deref()
                    .ok_or_else(|| "dsh needs --dsh-route-dir for its Magpie routes".to_owned())?;
                let rows = cards::dsh_catalog(route_dir)?;
                cards::dsh_choices(&rows, cards::DEFAULT_MODE, model.as_deref(), thinking.as_deref(), None, None)?;
            } else {
                cards::launch_flags(model.as_deref(), thinking.as_deref())?;
            }
            cards::model_selector(executor.as_deref())?;
            let path = match db {
                Some(path) => path,
                None => default_db_path()?,
            };
            if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let db = db::Db::open(&path).map_err(|error| error.to_string())?;
            // A dsh turn that a restart cut off resumes in its saved session with a new prompt.
            // The prompt that was already sent is never written again.
            cards::dsh_recover(&path, &dsh_bin, dsh_route_dir.as_deref())?;
            let tracker = cards::Tracker::from_db(&db).map_err(|error| error.to_string())?;
            let (bus, _) = tokio::sync::broadcast::channel(64);
            let state = std::sync::Arc::new(server::AppState {
                db,
                bus,
                tracker: std::sync::Mutex::new(tracker),
                ompsdk: std::sync::Mutex::default(),
                launch: cards::Launch {
                    session,
                    model,
                    thinking,
                    executor: cards::model_selector(executor.as_deref())?.map(str::to_owned),
                    engine,
                    ompsdk_socket: Some(ompsdk_socket.unwrap_or_else(ompsdk::default_socket)),
                    dsh_bin: Some(dsh_bin),
                    dsh_route_dir,
                    dagu_home,
                },
                allowed_hosts: allow_hosts,
                pinned_models: top_models,
            });
            server::serve(state, listen)
                .await
                .map_err(|error| error.to_string())
        }
        Commands::Emit { file } => {
            let mut input = String::new();
            if file == std::path::Path::new("-") {
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).map_err(|error| error.to_string())?;
            } else {
                input = std::fs::read_to_string(file).map_err(|error| error.to_string())?;
            }
            let event: events::CloudEvent = serde_json::from_str(&input).map_err(|error| error.to_string())?;
            print_json(client::ingest(&event)?)
        }
        Commands::Finding {
            source,
            title,
            situation,
            task,
            action,
            result,
            options,
            refs,
            files,
            org_id,
            cwd,
            priority,
            id,
        } => {
            if !(1..=5).contains(&priority) {
                return Err("priority must be between 1 and 5".into());
            }
            let options = if options.is_empty() { vec!["Do as recommended".to_string()] } else { options };
            let options: Vec<_> = options
                .into_iter()
                .enumerate()
                .map(|(index, label)| serde_json::json!({"label": label, "recommended": index == 0}))
                .collect();
            let files: Vec<String> = files
                .into_iter()
                .map(|path| {
                    std::path::absolute(&path)
                        .map(|path| path.to_string_lossy().into_owned())
                        .map_err(|error| format!("{}: {error}", path.display()))
                })
                .collect::<Result<_, _>>()?;
            let cwd = cwd
                .map(|path| path.to_string_lossy().into_owned())
                .or_else(|| std::env::current_dir().ok().map(|path| path.to_string_lossy().into_owned()))
                .unwrap_or_default();
            let event = events::CloudEvent {
                specversion: "1.0".into(),
                id: id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                source,
                r#type: events::T_FINDING.into(),
                subject: None,
                time: None,
                priority: Some(priority),
                data: serde_json::json!({
                    "title": title,
                    "star": {"situation": situation, "task": task, "action": action, "result": result},
                    "options": options,
                    "refs": refs,
                    "files": files,
                    "org_id": org_id,
                    "cwd": cwd
                }),
            };
            print_json(client::ingest(&event)?)
        }
        Commands::OmpsdkAudit { dry_run } => {
            let written = server::audit::request(&default_db_path()?, dry_run).await?;
            print_json(serde_json::json!({"cards_written":written,"dry_run":dry_run}))
        }
    }
}

fn default_db_path() -> Result<PathBuf, String> {
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME");
    let home = std::env::var_os("HOME");
    default_db_path_from(xdg_data_home.as_deref(), home.as_deref())
}

fn default_db_path_from(
    xdg_data_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, String> {
    if let Some(data_home) = xdg_data_home
        .map(std::path::Path::new)
        .filter(|path| path.is_absolute())
    {
        return Ok(data_home.join("triage/triage.db"));
    }
    let home = home
        .map(std::path::Path::new)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| "XDG_DATA_HOME or HOME must be an absolute path".to_string())?;
    Ok(home.join(".local/share/triage/triage.db"))
}

fn print_json(value: serde_json::Value) -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::default_db_path_from;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn default_db_path_uses_only_absolute_environment_paths() {
        let home = Some(std::ffi::OsStr::new("/home/triage-test"));
        let expected = PathBuf::from("/home/triage-test/.local/share/triage/triage.db");

        assert_eq!(
            default_db_path_from(Some(OsStr::new("")), home),
            Ok(expected.clone())
        );
        assert_eq!(
            default_db_path_from(Some(OsStr::new("relative")), home),
            Ok(expected)
        );
        assert!(default_db_path_from(None, Some(OsStr::new("relative-home"))).is_err());
    }
}
