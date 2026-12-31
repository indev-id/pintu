//! pintu: ask for access to servers and databases, get it for a while, and lose it by itself.

#[cfg(feature = "agent")]
mod agent;
mod ask;
mod cli;
#[cfg(feature = "server")]
mod server;

use clap::{Parser, Subcommand};

/// Temporary access to servers and databases. Ask, get a yes, connect. Afterwards the account is gone.
#[derive(Parser)]
#[command(name = "pintu", version, propagate_version = true, disable_help_subcommand = true)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(flatten)]
    Client(cli::Cmd),
    /// Run the server, with its web page.
    #[cfg(feature = "server")]
    Server {
        #[command(flatten)]
        opt: server::Options,
        #[command(subcommand)]
        cmd: Option<server::Cmd>,
    },
    /// Run the guard next to your servers and databases.
    #[cfg(feature = "agent")]
    Agent {
        #[command(flatten)]
        place: agent::Place,
        #[command(subcommand)]
        cmd: agent::Cmd,
    },
}

/// Until someone wants this program to stop: with Ctrl-C, by closing the terminal, or from the system. Counts from the
/// moment of the call, not from when it is waited for. While another program runs in the same terminal, Ctrl-C is meant
/// for that one, so then it doesn't count.
fn stopped(ctrl_c_counts: bool) -> impl std::future::Future<Output = ()> {
    #[cfg(unix)]
    let (mut int, mut term, mut hup) = {
        use tokio::signal::unix::{signal, SignalKind};
        let on = |k| signal(k).expect("can't listen to signals");
        (on(SignalKind::interrupt()), on(SignalKind::terminate()), on(SignalKind::hangup()))
    };
    async move {
        loop {
            #[cfg(unix)]
            tokio::select! { _ = int.recv() => {}, _ = term.recv() => return, _ = hup.recv() => return }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
            if ctrl_c_counts {
                return;
            }
        }
    }
}

/// `sudo pintu server setup-link` has to find the same data as the service, whose settings the installer keeps in a file.
#[cfg(feature = "server")]
fn installed_settings() {
    if std::env::args().nth(1).as_deref() != Some("server") {
        return;
    }
    for line in std::fs::read_to_string("/etc/pintu/pintu.env").unwrap_or_default().lines() {
        if let Some((k, v)) = line.trim().split_once('=').filter(|(k, _)| k.starts_with("PINTU_") && std::env::var_os(k).is_none()) {
            std::env::set_var(k, v.trim_matches('"'));
        }
    }
}

fn main() {
    // Before there is a second thread, which could read them at the same time.
    #[cfg(feature = "server")]
    installed_settings();
    tokio::runtime::Runtime::new().expect("can't start").block_on(start());
}

async fn start() {
    // More than one of our libraries brings encryption along, so say which one counts.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let filter = tracing_subscriber::EnvFilter::try_from_env("PINTU_LOG").unwrap_or_else(|_| "warn,pintu=info,tiberius=off".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_writer(std::io::stderr).with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr())).init();
    let done = match Args::parse().cmd {
        Cmd::Client(c) => cli::main(c).await,
        #[cfg(feature = "server")]
        Cmd::Server { opt, cmd } => server::main(opt, cmd).await.map(|_| 0),
        #[cfg(feature = "agent")]
        Cmd::Agent { place, cmd } => agent::main(place, cmd).await.map(|_| 0),
    };
    match done {
        // Not a plain return, which would wait for a question that still listens to the keyboard.
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("pintu: {e:#}");
            std::process::exit(1);
        }
    }
}
