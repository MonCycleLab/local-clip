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
//! Each stdin line becomes a simulated local copy: it is the node's current
//! clip (answers `LatestRequest`) and is broadcast to peers. Received clips
//! are printed. `@latest` runs a foreground pull and fetches the newest clip
//! (v0.5.0 plan §4.8).

use clap::{Parser, Subcommand};
use localclip_core::{crypto, ClipPayload, FetchResult, Node, NodeConfig, NodeEvent};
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

        /// Start with sync paused: online, but nothing is sent or applied.
        #[arg(long)]
        paused: bool,

        /// Test builds only (`--features test-support`): also dial this
        /// loopback peer directly, without mDNS. Repeatable.
        #[cfg(feature = "test-support")]
        #[arg(long = "peer")]
        peers: Vec<std::net::SocketAddr>,
    },

    /// Print a fresh random group code.
    GenCode,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // mdns_sd stays at warn unless RUST_LOG names it: at debug it prints TXT
    // records, which carry the group fingerprint (never in logs, D31).
    let env = std::env::var("RUST_LOG").unwrap_or_default();
    let spec = if env.trim().is_empty() { "info".to_string() } else { env };
    let mut filter = tracing_subscriber::EnvFilter::try_new(&spec)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    if !spec.contains("mdns_sd") {
        filter = filter.add_directive("mdns_sd=warn".parse().expect("static directive"));
    }
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let cli = Cli::parse();
    match cli.cmd {
        Cmd::GenCode => {
            println!("{}", crypto::generate_group_code());
            Ok(())
        }
        #[cfg(not(feature = "test-support"))]
        Cmd::Serve { name, code, port, id, paused } => serve(name, code, port, id, paused, Vec::new()).await,
        #[cfg(feature = "test-support")]
        Cmd::Serve { name, code, port, id, paused, peers } => serve(name, code, port, id, paused, peers).await,
    }
}

async fn serve(
    name: String,
    code: Option<String>,
    port: u16,
    id: Option<String>,
    paused: bool,
    peers: Vec<std::net::SocketAddr>,
) -> anyhow::Result<()> {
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
        platform: Some("cli".to_string()),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        paused,
        dial_all: false,
        discovery: localclip_core::DiscoveryMode::Builtin,
    };
    #[cfg(feature = "test-support")]
    if !peers.is_empty() {
        // Loopback test mode: one connection per pair, no mDNS.
        localclip_core::node::test_support_disable_mdns();
    }
    info!("starting node as {} ({})", name, device_id);
    let (node, mut events) = Node::start(cfg).await?;
    #[cfg(feature = "test-support")]
    for p in peers {
        node.add_static_peer(p);
    }
    #[cfg(not(feature = "test-support"))]
    let _ = peers;
    if paused {
        println!(">> sync paused (--paused): nothing will be sent or applied");
    }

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
                NodeEvent::PeerIncompatible { device_id, device_name, version } => {
                    println!(
                        "[peer incompatible] {} ({}) speaks protocol v{} — needs update",
                        device_name.as_deref().unwrap_or("(unknown)"),
                        device_id.as_deref().unwrap_or("?"),
                        version
                    );
                }
                NodeEvent::PeerIncompatibleGone { device_id } => {
                    println!("[peer incompatible gone] {}", device_id);
                }
                NodeEvent::LatestReadRequested { .. } => {}
                NodeEvent::DiscoveryDenied => {
                    println!("[discovery denied] local network permission refused");
                }
                NodeEvent::ClipReceived { from_name, payload, sensitive, .. } => match payload {
                    ClipPayload::Text { text } if sensitive => {
                        println!("[sensitive clip from {}] {}", from_name, text);
                    }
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
                    ClipPayload::Unknown => {}
                },
            }
        }
    });

    // Read stdin lines and broadcast them.
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    println!(">> text to broadcast; '@img <path>' image; '@latest' pull; '@sensitive <text>'; '@kick <id>' / '@unkick <id>' block control");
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
        if line.trim() == "@latest" {
            latest(&node).await;
            continue;
        }
        if let Some(text) = line.strip_prefix("@sensitive ") {
            match node.broadcast_text_v2(text.to_string(), true).await {
                Ok(r) => println!(">> sensitive sent: written={} skipped_no_cap={}", r.written, r.skipped_no_cap),
                Err(e) => println!(">> not sent: {e}"),
            }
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
                    node.set_latest_local(ClipPayload::Image {
                        format: format.clone(),
                        width: 0,
                        height: 0,
                        data: bytes.clone(),
                    });
                    match node.broadcast_image(format, 0, 0, bytes).await {
                        Ok(()) => println!(">> broadcast image {} ({} bytes)", path.trim(), len),
                        Err(e) => println!(">> not sent: {e}"),
                    }
                }
                Err(e) => println!(">> failed to read {}: {}", path.trim(), e),
            }
            continue;
        }
        node.set_latest_local(ClipPayload::Text { text: line.clone() });
        if let Err(e) = node.broadcast_text(line).await {
            println!(">> not sent: {e}");
        }
    }
    // stdin closed: leave the group cleanly (unregister mDNS, close sessions).
    node.shutdown().await?;
    Ok(())
}

/// `@latest`: foreground pull (2.5 s), pick the newest answer by copy time,
/// fetch its content and print both.
async fn latest(node: &Node) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2500);
    let res = node.foreground_pull(&[], deadline).await;
    println!(
        "[latest] online={} answers_with_clip={} without_latest={}",
        res.online.len(),
        res.candidates.len(),
        res.without_latest
    );
    let Some(c) = res.candidates.iter().max_by_key(|c| c.copied_at_ms.map(|t| (1, t)).unwrap_or((0, 0))) else {
        println!("[latest] none");
        return;
    };
    let s = &c.summary;
    println!(
        "[latest] from {}: source={} seq={} kind={} bytes={} age_ms={} fetchable={}",
        c.from_name,
        s.source,
        s.source_seq,
        s.kind,
        s.bytes,
        s.age_ms.map(|a| a.to_string()).unwrap_or_else(|| "-".into()),
        s.fetchable
    );
    match node.fetch_latest(&c.from, &s.source, s.source_seq, std::time::Duration::from_secs(5)).await {
        FetchResult::Ok { payload: ClipPayload::Text { text } } => println!("[latest content] {text}"),
        FetchResult::Ok { payload: ClipPayload::Image { format, data, .. } } => {
            println!("[latest content] image {format} ({} bytes)", data.len())
        }
        other => println!("[latest content] {}", fetch_result_name(&other)),
    }
}

fn fetch_result_name(r: &FetchResult) -> &'static str {
    match r {
        FetchResult::Ok { .. } => "ok",
        FetchResult::Gone => "gone",
        FetchResult::TooLarge => "too_large",
        FetchResult::Unavailable => "unavailable",
        FetchResult::Timeout => "timeout",
        FetchResult::NotConnected => "not_connected",
    }
}

fn uuid_short() -> String {
    let id = uuid::Uuid::new_v4();
    id.simple().to_string()[..8].to_string()
}
