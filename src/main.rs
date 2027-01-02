mod client;
mod compact;
mod config;
mod guard;
mod identity;
mod inbound;
mod server;
mod stats;
mod tunnel;
mod vpn;
mod web;
mod wire;
use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use lyris::{dns, fec, router};
use serde_json::json;
use std::{io::Read, path::PathBuf};
use tokio::time::timeout;

#[derive(Parser)]
#[command(version, about = "Lyris authenticated proxy and administration")]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Initialize a new authority and server directory.
    Init {
        #[arg(long)]
        dir: PathBuf,
        #[arg(long, default_value = "0.0.0.0:4433")]
        listen: String,
        #[arg(long)]
        addr: String,
        #[arg(long)]
        server_name: String,
        #[arg(long)]
        allow_private: bool,
    },
    /// Write a fresh server certificate and key under the same trust anchor.
    RenewServer {
        #[arg(long)]
        dir: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Provision, rotate or revoke an individual identity.
    Users {
        #[arg(value_parser=["add","invite","rotate","revoke","list"])]
        action: String,
        user: Option<String>,
        /// Only for invite. Write a private SVG instead of printing the token.
        #[arg(long)]
        qr: Option<PathBuf>,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Export a sensitive device profile. Treat the URI like a password.
    Node {
        file: String,
        /// Issue a ten-minute compact TCP enrollment for this existing device.
        #[arg(long)]
        link_dir: Option<PathBuf>,
        #[arg(long)]
        qr: Option<PathBuf>,
    },
    /// Read a one-time invite from stdin and emit the new device JSON to stdout.
    Enroll {
        file: String,
    },
    Server {
        file: String,
    },
    Client {
        file: String,
    },
    Check {
        file: String,
        #[arg(long)]
        server: bool,
    },
    Summary {
        socket: String,
    },
    Status {
        socket: String,
    },
    Stop {
        socket: String,
    },
    Network {
        socket: String,
    },
    Reload {
        socket: String,
    },
    /// Authenticate the entire configured path without contacting a test website.
    ProbeChain {
        file: String,
    },
    Probe {
        file: String,
        /// Time an HTTPS 204 request through this node after TLS setup.
        #[arg(long)]
        cloudflare: bool,
        /// Read a node with its transport preset from the same private input.
        #[arg(long)]
        with_settings: bool,
    },
    Route {
        file: String,
        host: String,
        port: u16,
        network: String,
        #[arg(long)]
        uid: Option<u32>,
        #[arg(long)]
        package: Option<String>,
        #[arg(long, default_value = "mixed")]
        inbound: String,
    },
    Dns {
        file: String,
        host: String,
    },
    Guard(guard::Options),
    /// Hand off Root interception to an independent supervised session.
    Daemon(guard::Options),
    /// Consume a same-UID VPN TUN descriptor delivered over tun.sock.
    Vpn {
        file: String,
    },
    Recover {
        uid: u32,
    },
    #[command(hide = true)]
    Watch {
        uid: u32,
        tag: u32,
    },
}
pub async fn shutdown() {
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM");
    tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
}
// Bulk TLS/QUIC crypto, TUN packet I/O and per-flow pumping must not share a
// two-thread executor. Use the runtime's CPU-affinity-aware default pool.
#[tokio::main]
async fn main() -> Result<()> {
    lyris::crypto_provider()
        .as_ref()
        .clone()
        .install_default()
        .ok();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lyris=info".into()),
        )
        .init();
    let args = Cli::parse();
    match args.cmd {
        Command::Init {
            dir,
            listen,
            addr,
            server_name,
            allow_private,
        } => identity::init(&dir, listen, addr, server_name, allow_private)?,
        Command::RenewServer { dir, out } => identity::renew(&dir, &out)?,
        Command::Users {
            action,
            user,
            dir,
            qr,
        } => {
            ensure!(qr.is_none() || action == "invite", "--qr requires invite");
            if action == "list" {
                let entries: identity::Users =
                    config::read(dir.join("users.json").to_str().context("path")?)?;
                for u in entries.keys() {
                    println!("{u}");
                }
            } else {
                identity::manage(
                    &action,
                    &user.context("user required")?,
                    &dir,
                    qr.as_deref(),
                )?;
            }
        }
        Command::Node { file, qr, link_dir } => {
            let cfg: config::Client = config::read(&file)?;
            ensure!(cfg.nodes.len() == 1, "expected one node");
            let uri = if let Some(dir) = link_dir {
                identity::compact_link(&dir, &cfg.nodes[0])?
            } else {
                format!(
                    "lyris://v1/{}",
                    identity::encode(serde_json::to_vec(&cfg.nodes[0])?)
                )
            };
            if let Some(out) = qr {
                identity::qr(&uri, &out)?;
            } else {
                println!("{uri}");
            }
        }
        Command::Enroll { file } => {
            ensure!(file == "-", "read secret from stdin using -");
            let mut uri = String::new();
            std::io::stdin().take(8193).read_to_string(&mut uri)?;
            ensure!(uri.len() <= 8192, "oversized invite");
            let n = timeout(tunnel::SETUP, tunnel::enroll(uri.trim())).await??;
            println!("{}", serde_json::to_string(&n)?);
        }
        Command::Server { file } => server::run(&file).await?,
        Command::Client { file } => client::run(&file, false).await?,
        Command::Vpn { file } => client::run(&file, true).await?,
        Command::Daemon(options) => guard::daemon(options).await?,
        Command::Check {
            file,
            server: is_server,
        } => {
            if is_server {
                server::check(config::read(&file)?)?
            } else {
                client::App::new(config::read(&file)?, stats::Stats::new())?;
            }
            println!("OK");
        }
        Command::Summary { socket } => client::control(&socket, "summary").await?,
        Command::Status { socket } => client::control(&socket, "status").await?,
        Command::Stop { socket } => client::control(&socket, "stop").await?,
        Command::Reload { socket } => client::control(&socket, "reload").await?,
        Command::Network { socket } => client::control(&socket, "network").await?,
        Command::ProbeChain { file } => {
            let app = client::App::new(config::read(&file)?, stats::Stats::new())?;
            println!("{}", app.probe_chain().await?);
        }
        Command::Probe {
            file,
            cloudflare,
            with_settings,
        } => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ProbeInput {
                node: config::Node,
                preset: String,
                custom: Option<fec::Custom>,
            }
            let (node, settings) = if with_settings {
                let input: ProbeInput = config::read(&file)?;
                (input.node, fec::Settings::new(&input.preset, input.custom)?)
            } else {
                (config::read(&file)?, fec::Settings::new("auto", None)?)
            };
            let p = tunnel::Peer::new(node, settings, stats::Stats::new())?;
            let start = std::time::Instant::now();
            if cloudflare {
                let (elapsed, setup) = p.cloudflare_probe().await?;
                println!(
                    "{}",
                    json!({"rtt_ms":elapsed.median.as_millis(), "setup_ms":setup.as_millis(),
                    "samples":elapsed.count, "min_ms":elapsed.min.as_millis(), "max_ms":elapsed.max.as_millis()})
                );
            } else {
                timeout(tunnel::SETUP, p.probe()).await??;
                println!("{}", json!({"rtt_ms":start.elapsed().as_millis()}));
            }
        }
        Command::Route {
            file,
            host,
            port,
            network,
            uid,
            package,
            inbound,
        } => {
            let c: config::Client = config::read(&file)?;
            let (r, _) = c.validate()?;
            let flow = router::Flow {
                host: &host,
                port,
                network: &network,
                inbound: &inbound,
                uid,
                package: package
                    .as_deref()
                    .or_else(|| uid.and_then(|id| c.packages.get(&id).map(String::as_str))),
            };
            let d = r.explain(&flow);
            let app = client::App::new(c, stats::Stats::new())?;
            let mut v = serde_json::to_value(&d)?;
            if d.outbound == "proxy" && !app.cfg.chain.is_empty() {
                v["chain"] = serde_json::to_value(&app.cfg.chain)?;
            }
            v["dns"] = serde_json::to_value(app.dns.explain(&host))?;
            println!("{v}");
        }
        Command::Dns { file, host } => {
            let a = client::App::new(config::read(&file)?, stats::Stats::new())?;
            println!(
                "{}",
                json!({"answers":a.dns.resolve(&host).await?,"route":a.dns.explain(&host)})
            );
        }
        Command::Guard(options) => guard::run(options).await?,
        Command::Recover { uid } => guard::recover(uid)?,
        Command::Watch { uid, tag } => guard::watch(uid, tag)?,
    }
    Ok(())
}
