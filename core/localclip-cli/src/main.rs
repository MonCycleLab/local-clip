//! Development CLI for testing the LocalClip core without GUIs.
//!
//! Run two terminals:
//!
//! ```text
//! # Terminal A (creates a fresh group)
//! localclip serve --name laptop
//!
//! # It prints the group code, e.g. 427315.
//!
//! # Terminal B (joins the same group)
//! localclip serve --name desktop --code 427315
//! ```
//!
//! Each stdin line becomes a simulated clipboard update broadcast to peers.
//! Received clips are printed.

use clap::{Parser, Subcommand};
use localclip_core::{crypto, ClipPayload, Node, NodeConfig, NodeEvent};
use tokio::io::{AsyncBufReadExt, BufReader};
use tracing::info;

#[derive(Parser)]
#[command(name = "localclip", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a node and read stdin lines as clipboard updates.
    Serve {
        /// Human-readable name shown on other devices.
        #[arg(long)]
        name: String,

        /// Group code. If omitted, a new one is generated and printed.
        #[arg(long)]
        code: Option<String>,

        /// TCP port for peer connections. 0 = pick an ephemeral one.
        #[arg(long, default_value_t = 0)]
        port: u16,

        /// Pin a stable device id (otherwise a random one is derived from the
        /// name). Useful for testing reconnect of the same identity.
        #[arg(long)]
        id: Option<String>,
    },

    /// Print a fresh random group code.
    GenCode,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    match cli.cmd {
        Cmd::GenCode => {
            println!("{}", crypto::generate_group_code());
            Ok(())
        }
        Cmd::Serve { name, code, port, id } => serve(name, code, port, id).await,
    }
}

async fn serve(name: String, code: Option<String>, port: u16, id: Option<String>) -> anyhow::Result<()> {
    let code = code.unwrap_or_else(|| {
        let c = crypto::generate_group_code();
        println!(">> generated group code: {c}");
        println!(">> share this with other devices to join the same group");
        c
    });

    let device_id = id.unwrap_or_else(|| format!("{}-{}", name, &uuid_short()));
    let cfg = NodeConfig {
        device_id: device_id.clone(),
        device_name: name.clone(),
        group_code: code.clone(),
        listen_port: port,
        blocked_device_ids: Vec::new(),
    };
    info!("starting node as {} ({})", name, device_id);
    let (node, mut events) = Node::start(cfg).await?;

    // Spawn the event printer.
    tokio::spawn(async move {
        while let Some(evt) = events.recv().await {
            match evt {
                NodeEvent::PeerOnline(p) => {
                    println!("[peer online] {} ({})", p.device_name, p.device_id);
                }
                NodeEvent::PeerOffline { device_id } => {
                    println!("[peer offline] {}", device_id);
                }
                NodeEvent::ClipReceived { from_name, payload, .. } => match payload {
                    ClipPayload::Text { text } => {
                        println!("[clip from {}] {}", from_name, text);
                    }
                    ClipPayload::Image { format, width, height, data } => {
                        println!(
                            "[image from {}] {} {}x{} ({} bytes)",
                            from_name,
                            format,
                            width,
                            height,
                            data.len()
                        );
                    }
                },
            }
        }
    });

    // Read stdin lines and broadcast them.
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    println!(">> text to broadcast; '@img <path>' image; '@kick <id>' / '@unkick <id>' block control");
    while let Some(line) = reader.next_line().await? {
        if line.is_empty() {
            continue;
        }
        if let Some(id) = line.strip_prefix("@kick ") {
            node.block_device(id.trim()).await;
            println!(">> kicked {}", id.trim());
            continue;
        }
        if let Some(id) = line.strip_prefix("@unkick ") {
            node.unblock_device(id.trim()).await;
            println!(">> unkicked {}", id.trim());
            continue;
        }
        if let Some(path) = line.strip_prefix("@img ") {
            match std::fs::read(path.trim()) {
                Ok(bytes) => {
                    let len = bytes.len();
                    // Dimensions are metadata only; the CLI doesn't decode the
                    // image, so report 0x0. The format tag is inferred from the
                    // extension (defaults to png).
                    let format = std::path::Path::new(path.trim())
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("png")
                        .to_lowercase();
                    node.broadcast_image(format, 0, 0, bytes).await;
                    println!(">> broadcast image {} ({} bytes)", path.trim(), len);
                }
                Err(e) => println!(">> failed to read {}: {}", path.trim(), e),
            }
            continue;
        }
        node.broadcast_text(line).await;
    }
    Ok(())
}

fn uuid_short() -> String {
    let id = uuid::Uuid::new_v4();
    id.simple().to_string()[..8].to_string()
}
