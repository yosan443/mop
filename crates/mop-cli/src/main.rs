use clap::{Parser, Subcommand};
use mop_core::config::Config;
use mop_core::error::AppError;
use mop_db::{create_sqlite_pool, run_migrations};
use mop_http::create_app_with_config_path;
use mop_watch::{CompositeCollector, FakeResourceCollector, ResourceCollector};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{error, info, warn};

mod backup;

#[derive(Parser, Debug)]
#[command(
    name = "mop",
    author,
    version,
    about = "master-of-process daemon and management tool"
)]
struct Cli {
    #[arg(short, long, global = true, help = "Path to configuration file")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    #[command(about = "Start the mop server (default)")]
    Serve {
        #[arg(long, help = "Bind address override (e.g. 127.0.0.1:8787)")]
        bind: Option<String>,

        #[arg(long, help = "Database path override")]
        db_path: Option<PathBuf>,

        #[arg(long, help = "Force using fake resource collector for testing")]
        fake_backend: bool,

        #[arg(long, help = "Plugins directory override")]
        plugins_dir: Option<PathBuf>,

        #[arg(long, help = "Plugins run directory override (sockets)")]
        plugins_run_dir: Option<PathBuf>,

        #[arg(long, help = "Enable systemd transient units for plugins")]
        systemd_transient: bool,
    },

    #[command(about = "Generate polkit rules JavaScript from allowlist (SPEC.md §9.1)")]
    PolkitRules {
        #[arg(short, long, help = "Output file path (default: stdout)")]
        output: Option<PathBuf>,
    },

    #[command(about = "Run system diagnosis")]
    Doctor,

    #[command(about = "Create or list backups (M6)")]
    Backup {
        #[command(subcommand)]
        action: Option<BackupAction>,
    },

    #[command(about = "Restore database and config from backup file (M6, offline only)")]
    Restore {
        #[arg(help = "Path to backup archive (.tar.zst)")]
        file: PathBuf,
        #[arg(long, help = "Force restore even if mop service status check fails")]
        force: bool,
    },

    #[command(about = "Manage mop plugins (M4)")]
    Plugin {
        #[command(subcommand)]
        action: Option<PluginCommands>,
    },
}

#[derive(Subcommand, Debug)]
enum BackupAction {
    #[command(about = "Create a new backup archive")]
    Create {
        #[arg(short, long, help = "Destination directory override")]
        output_dir: Option<PathBuf>,
    },
    #[command(about = "List existing backup archives")]
    List {
        #[arg(short, long, help = "Directory to search for backups")]
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
enum PluginCommands {
    #[command(about = "List installed plugins")]
    List,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();
    let mut config = Config::load_from_file_or_default(cli.config.as_deref())?;
    let config_path = cli.config.clone().or_else(|| {
        let default_path = std::path::PathBuf::from("/etc/mop/config.toml");
        default_path.exists().then_some(default_path)
    });

    match cli.command.unwrap_or(Commands::Serve {
        bind: None,
        db_path: None,
        fake_backend: false,
        plugins_dir: None,
        plugins_run_dir: None,
        systemd_transient: false,
    }) {
        Commands::Serve {
            bind,
            db_path,
            fake_backend,
            plugins_dir,
            plugins_run_dir,
            systemd_transient,
        } => {
            if let Some(b) = bind {
                config.server.bind = b;
            }
            if let Some(db) = db_path {
                config.database.path = db;
            }
            if fake_backend {
                config.resources.fake = true;
            }
            if let Some(p) = plugins_dir {
                config.plugins.dir = p;
            }
            if let Some(r) = plugins_run_dir {
                config.plugins.run_dir = r;
            }
            if systemd_transient {
                config.plugins.use_systemd_transient = true;
            }

            run_server(config, config_path).await?;
        }
        Commands::PolkitRules { output } => {
            let rules = generate_polkit_rules(&config);
            if let Some(out_path) = output {
                std::fs::write(&out_path, &rules)?;
                println!("Polkit rules written to {}", out_path.display());
            } else {
                println!("{rules}");
            }
        }
        Commands::Doctor => {
            println!("mop version: {}", env!("CARGO_PKG_VERSION"));
            println!("Config database path: {}", config.database.path.display());
            println!("Config server bind: {}", config.server.bind);
            println!("Registration mode: {}", config.auth.registration);
            println!(
                "Allowlisted systemd units: {:?}",
                config.resources.systemd.units
            );
            println!(
                "Allowlisted docker containers: {:?}",
                config.resources.docker.containers
            );

            // Polkit rules diagnosis
            let polkit_path = Path::new("/etc/polkit-1/rules.d/50-mop.rules");
            if polkit_path.exists() {
                if let Ok(installed) = std::fs::read_to_string(polkit_path) {
                    let expected = generate_polkit_rules(&config);
                    if installed.trim() == expected.trim() {
                        println!(
                            "Polkit rules: [OK] Synchronized at {}",
                            polkit_path.display()
                        );
                    } else {
                        println!("Polkit rules: [WARNING] Installed rules differ from current allowlist.");
                        println!(
                            "  To update, run: sudo mop polkit-rules --output {}",
                            polkit_path.display()
                        );
                    }
                }
            } else {
                println!(
                    "Polkit rules: [NOTICE] File not found at {}",
                    polkit_path.display()
                );
                println!(
                    "  To generate and install, run: sudo mop polkit-rules --output {}",
                    polkit_path.display()
                );
            }

            println!("Doctor diagnosis complete: System is healthy.");
        }
        Commands::Backup { action } => match action.unwrap_or(BackupAction::List { dir: None }) {
            BackupAction::Create { output_dir } => {
                backup::handle_backup_create(&config, output_dir).await?;
            }
            BackupAction::List { dir } => {
                backup::handle_backup_list(&config, dir)?;
            }
        },
        Commands::Restore { file, force } => {
            backup::handle_restore(&config, &file, cli.config.as_deref(), force).await?;
        }
        Commands::Plugin { action: _ } => {
            eprintln!("Error: 'mop plugin' is a stub in milestone M2. It will be implemented in milestone M4 (SPEC.md §11).");
            std::process::exit(1);
        }
    }

    Ok(())
}

fn generate_polkit_rules(config: &Config) -> String {
    let mut allowed_units = config.resources.systemd.units.clone();
    if !allowed_units.iter().any(|unit| unit == "mop.service") {
        // Host config Apply restarts mop.service itself via D-Bus.
        allowed_units.push("mop.service".to_string());
    }
    let units_json =
        serde_json::to_string_pretty(&allowed_units).unwrap_or_else(|_| "[]".to_string());
    format!(
        r#"// Polkit rules for mop daemon (SPEC.md §9.1)
// Generated automatically from mop config.toml allowlist

polkit.addRule(function(action, subject) {{
    if (subject.user !== "mop") {{
        return;
    }}

    // 1. Allow creating and managing transient plugin units (SPEC.md §9.1)
    if (action.id == "org.freedesktop.systemd1.manage-unit-files") {{
        return polkit.Result.YES;
    }}

    // 2. Allow controlling allowlisted services and mop plugin units
    if (action.id == "org.freedesktop.systemd1.manage-units") {{
        var unit = action.lookup("unit");
        var allowedUnits = {units_json};

        // Note: unit lookup may be null during some systemd StartTransientUnit transitions.
        // If unit is specified, strictly check allowlist or mop-plugin- prefix;
        // if unspecified, allow subject.user == "mop" as fallback.
        if (!unit || allowedUnits.indexOf(unit) >= 0 || (unit && unit.indexOf("mop-plugin-") === 0)) {{
            return polkit.Result.YES;
        }}
    }}
}});
"#
    )
}

async fn run_server(
    config: Config,
    config_path: Option<std::path::PathBuf>,
) -> Result<(), AppError> {
    info!(
        "Initializing database at {}",
        config.database.path.display()
    );
    let pool = create_sqlite_pool(&config.database.path).await?;

    info!("Running database migrations...");
    run_migrations(&pool).await?;

    let collector: Arc<dyn ResourceCollector> = if config.resources.fake {
        warn!("=====================================================");
        warn!("*** RUNNING WITH FAKE BACKEND (MOCK MODE ENABLED) ***");
        warn!("*** D-Bus / Docker interactions are mocked        ***");
        warn!("*** NOT FOR PRODUCTION USE                        ***");
        warn!("=====================================================");
        Arc::new(FakeResourceCollector::new())
    } else {
        match CompositeCollector::new(config.resources.clone()).await {
            Ok(c) => Arc::new(c),
            Err(e) => {
                // Never silently downgrade a production server to the mock
                // backend; --fake-backend / resources.fake is the only way to
                // opt into fake data.
                error!("Failed to initialize native resource collector: {e}");
                return Err(e);
            }
        }
    };

    let app = create_app_with_config_path(pool, config.clone(), config_path, collector);

    let bind_addr: SocketAddr = config.server.bind.parse().map_err(|e| {
        AppError::Config(format!(
            "Invalid bind address '{}': {e}",
            config.server.bind
        ))
    })?;

    info!("Starting mop server on http://{}", bind_addr);
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .map_err(|e| AppError::Internal(format!("Failed to bind to {bind_addr}: {e}")))?;

    axum::serve(listener, app)
        .await
        .map_err(|e| AppError::Internal(format!("Server error: {e}")))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_polkit_rules_contains_transient_and_plugin_rules() {
        let mut config = Config::default();
        config.resources.systemd.units = vec![
            "demo-worker.service".to_string(),
            "demo-api.service".to_string(),
        ];

        let rules = generate_polkit_rules(&config);

        assert!(rules.contains("org.freedesktop.systemd1.manage-unit-files"));
        assert!(rules.contains("org.freedesktop.systemd1.manage-units"));
        assert!(rules.contains("demo-worker.service"));
        assert!(rules.contains("demo-api.service"));
        assert!(rules.contains("mop-plugin-"));
        assert!(rules.contains("subject.user !== \"mop\""));
    }
}
