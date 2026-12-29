use clap::{Parser, Subcommand};
use rust_mini_db::{DbOptions, MiniDb};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;
use tracing::error;
use tracing_subscriber::EnvFilter;

/// CLI for inspecting, operating, and benchmarking the MiniDb LSM storage engine.
#[derive(Debug, Parser)]
#[command(name = "minidb", version, about)]
struct Cli {
    /// Path to the database directory
    #[arg(short = 'd', long, default_value = "./data", env = "MINIDB_DIR")]
    dir: PathBuf,

    /// MemTable flush threshold in bytes
    #[arg(long, default_value_t = 2 * 1024 * 1024, env = "MINIDB_MEMTABLE_BYTES")]
    memtable_bytes: usize,

    /// Enable fsync on every WAL write
    #[arg(long, default_value_t = false, env = "MINIDB_SYNC_WRITES")]
    sync_writes: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Store a key-value pair
    Put { key: String, value: String },
    /// Fetch a value by key
    Get { key: String },
    /// Delete a key
    Delete { key: String },
    /// Scan a key range [start, end) or a prefix
    Scan {
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        end: Option<String>,
        /// Match keys starting with this prefix instead of specifying range bounds
        #[arg(long, conflicts_with_all = ["start", "end"])]
        prefix: Option<String>,
    },
    /// Force MemTable flush and SSTable compaction
    Compact,
    /// Print storage engine statistics as JSON
    Stats,
    /// Run a quick write/read throughput benchmark
    Bench {
        #[arg(short = 'n', long, default_value_t = 10_000)]
        keys: usize,
    },
}

fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let opts = DbOptions {
        memtable_max_bytes: cli.memtable_bytes,
        sync_writes: cli.sync_writes,
        ..Default::default()
    };

    let db = match MiniDb::open(&cli.dir, opts) {
        Ok(db) => db,
        Err(e) => {
            error!(error = %e, "failed to open database");
            return ExitCode::FAILURE;
        }
    };

    match cli.command {
        Commands::Put { key, value } => {
            if let Err(e) = db.put(key.as_bytes(), value.as_bytes()) {
                error!(error = %e, "put failed");
                return ExitCode::FAILURE;
            }
            println!("OK");
        }
        Commands::Get { key } => match db.get(key.as_bytes()) {
            Ok(Some(v)) => println!("{}", String::from_utf8_lossy(&v)),
            Ok(None) => {
                println!("(nil)");
                return ExitCode::from(1);
            }
            Err(e) => {
                error!(error = %e, "get failed");
                return ExitCode::FAILURE;
            }
        },
        Commands::Delete { key } => {
            if let Err(e) = db.delete(key.as_bytes()) {
                error!(error = %e, "delete failed");
                return ExitCode::FAILURE;
            }
            println!("OK");
        }
        Commands::Scan { start, end, prefix } => {
            let result = match prefix {
                Some(prefix) => db.prefix_scan(prefix.as_bytes()),
                None => db.scan(
                    start.as_deref().map(str::as_bytes),
                    end.as_deref().map(str::as_bytes),
                ),
            };
            match result {
                Ok(pairs) => {
                    for (k, v) in pairs {
                        println!(
                            "{} = {}",
                            String::from_utf8_lossy(&k),
                            String::from_utf8_lossy(&v)
                        );
                    }
                }
                Err(e) => {
                    error!(error = %e, "scan failed");
                    return ExitCode::FAILURE;
                }
            }
        }
        Commands::Compact => {
            if let Err(e) = db.compact() {
                error!(error = %e, "compact failed");
                return ExitCode::FAILURE;
            }
            println!("Compacted.");
        }
        Commands::Stats => {
            let stats = db.stats();
            println!("{}", serde_json::to_string_pretty(&stats).unwrap());
        }
        Commands::Bench { keys } => {
            let t0 = Instant::now();
            for i in 0..keys {
                let k = format!("bench-key-{i:08}");
                let v = format!("payload-value-{i:08}-0123456789abcdef");
                if let Err(e) = db.put(k.as_bytes(), v.as_bytes()) {
                    error!(error = %e, "bench put failed");
                    return ExitCode::FAILURE;
                }
            }
            let write_elapsed = t0.elapsed();

            let t1 = Instant::now();
            for i in 0..keys {
                let k = format!("bench-key-{i:08}");
                if let Err(e) = db.get(k.as_bytes()) {
                    error!(error = %e, "bench get failed");
                    return ExitCode::FAILURE;
                }
            }
            let read_elapsed = t1.elapsed();

            println!(
                "Writes: {keys} ops in {:.3}s ({:.0} ops/s)",
                write_elapsed.as_secs_f64(),
                keys as f64 / write_elapsed.as_secs_f64().max(1e-6)
            );
            println!(
                "Reads:  {keys} ops in {:.3}s ({:.0} ops/s)",
                read_elapsed.as_secs_f64(),
                keys as f64 / read_elapsed.as_secs_f64().max(1e-6)
            );
        }
    }

    ExitCode::SUCCESS
}
