//! `horizon-server` binary.
//!
//! Order matters (ADR-0001 §2): parse the command line, then load and validate
//! the config, and only then build the tokio runtime — an invalid config exits
//! before any socket or task exists.
//!
//! Exit codes: `0` clean shutdown, `1` config or start failure, `2` command-line
//! misuse or a second SIGTERM/SIGINT during the drain.

use horizon_server::config::{self, CliCommand, USAGE};
use horizon_server::logging;
use horizon_server::runtime::Server;

fn main() {
    let code = run();
    if code != 0 {
        std::process::exit(code);
    }
}

fn run() -> i32 {
    let command = match config::parse_cli(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("ERROR horizon-server: {error}\n\n{USAGE}");
            return 2;
        }
    };
    let cli = match command {
        CliCommand::Help => {
            println!("{USAGE}");
            return 0;
        }
        CliCommand::Version => {
            println!("horizon-server {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        CliCommand::Run(cli) => cli,
    };

    // Config first: validation failures name the file and the field and exit 1
    // before the runtime, the listener or any task exists.
    let config = match config::load(&cli) {
        Ok(config) => config,
        Err(error) => {
            logging::error(&error.to_string());
            logging::error("startup aborted: invalid configuration (exit 1)");
            return 1;
        }
    };
    logging::info(&config.config_line());
    let flags = config.feature_flags_enabled();
    if flags.is_empty() {
        logging::info("feature flags: none enabled (I0 ships every gameplay flag off)");
    } else {
        logging::warn(&format!("feature flags enabled: {} {flags:?}", flags.len()));
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(config.worker_threads)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            logging::error(&format!("tokio runtime build failed: {error}"));
            return 1;
        }
    };

    let result = runtime.block_on(async move {
        let server = Server::bind(config).await?;
        server.run().await
    });
    match result {
        Ok(report) => {
            logging::info(&report.summary());
            0
        }
        Err(error) => {
            logging::error(&format!("server failed: {error}"));
            1
        }
    }
}
