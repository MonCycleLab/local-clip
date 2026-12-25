use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::net::IpAddr;
use thiserror::Error;
use tokio::sync::mpsc;

use crate::crypto::{fingerprint_hex, GroupFingerprint};
use crate::protocol::PROTOCOL_VERSION;

/// mDNS service type we advertise and browse for.
pub const SERVICE_TYPE: &str = "_localclip._tcp.local.";

/// Properties keys in our mDNS TXT record.
const TXT_DEVICE_ID: &str = "did";
const TXT_DEVICE_NAME: &str = "name";
const TXT_GROUP_FP: &str = "gfp";
const TXT_VERSION: &str = "v";
const TXT_OS: &str = "os";

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error("mdns: {0}")]
    Mdns(#[from] mdns_sd::Error),
}

/// A peer discovered on the local network that belongs to our group.
///
/// mDNS reports every interface address the peer advertises (IPv4, IPv6
/// link-local, ULA, VPN ranges, ...), most of which may not be routable from
/// us. We carry them all so the dialer can try each until one connects.
#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub device_name: String,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
    /// TXT `os` (empty if the peer didn't advertise it).
    pub platform: String,
}

/// An event emitted by the discovery loop.
#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    /// A peer in our group just became visible.
    Found(DiscoveredPeer),
    /// A previously-known peer's mDNS record was removed.
    Lost { device_id: String },
    /// A device in our group advertises a different protocol version
    /// (TXT `v` missing counts as 1). It must not be dialed; the UI asks the
    /// user to update it.
    Incompatible {
        device_id: String,
        device_name: String,
        version: u32,
    },
}

/// Protocol version from a TXT `v` value. Missing means 1 (v1 builds always
/// advertised it, but be lenient); unparsable means 0 (never compatible).
pub fn parse_txt_version(v: Option<&str>) -> u32 {
    match v {
        None => 1,
        Some(s) => s.trim().parse().unwrap_or(0),
    }
}

/// Owns the mDNS daemon, our registration and the browse thread so the node
/// can stop them deterministically (plan §4.1).
pub struct DiscoveryHandle {
    daemon: ServiceDaemon,
    fullname: String,
    browse_thread: Option<std::thread::JoinHandle<()>>,
}

impl DiscoveryHandle {
    /// Ask peers to re-confirm `device_id`'s record now (RFC 6762 §10.4).
    /// If it stays silent for mdns-sd's verify timeout (10 s), the record is
    /// flushed and [`DiscoveryEvent::Lost`] follows. Needed for devices that
    /// leave without a goodbye packet (v1 never sends one), whose records
    /// would otherwise linger for the full TTL.
    pub fn verify(&self, device_id: &str) {
        let name = format!("{device_id}.{SERVICE_TYPE}");
        if let Err(e) = self.daemon.verify(name, mdns_sd::VERIFY_TIMEOUT_DEFAULT) {
            tracing::debug!(%device_id, error = %e, "mdns verify failed");
        }
    }

    /// Unregister our service, stop the daemon and join the browse thread.
    /// Each wait is bounded by `deadline`; returns an error naming the step
    /// that failed or timed out (the remaining steps are still attempted).
    pub async fn shutdown(mut self, deadline: tokio::time::Instant) -> Result<(), String> {
        let mut first_err: Option<String> = None;
        let mut note = |e: String| {
            if first_err.is_none() {
                first_err = Some(e);
            }
        };

        match self.daemon.unregister(&self.fullname) {
            Ok(rx) => match tokio::time::timeout_at(deadline, rx.recv_async()).await {
                Ok(Ok(mdns_sd::UnregisterStatus::OK)) => {}
                Ok(Ok(other)) => note(format!("mdns unregister: {other:?}")),
                Ok(Err(e)) => note(format!("mdns unregister: {e}")),
                Err(_) => note("mdns unregister: timed out".into()),
            },
            Err(e) => note(format!("mdns unregister: {e}")),
        }

        match self.daemon.shutdown() {
            Ok(rx) => match tokio::time::timeout_at(deadline, rx.recv_async()).await {
                Ok(Ok(mdns_sd::DaemonStatus::Shutdown)) => {}
                Ok(Ok(other)) => note(format!("mdns shutdown: {other:?}")),
                // The daemon may drop the reply channel as it exits.
                Ok(Err(_)) => {}
                Err(_) => note("mdns shutdown: timed out".into()),
            },
            Err(e) => note(format!("mdns shutdown: {e}")),
        }

        // The browse channel disconnects once the daemon thread is gone, which
        // ends the browse thread's recv loop.
        if let Some(t) = self.browse_thread.take() {
            let joined = tokio::task::spawn_blocking(move || t.join());
            match tokio::time::timeout_at(deadline, joined).await {
                Ok(Ok(Ok(()))) => {}
                Ok(_) => note("mdns browse thread panicked".into()),
                Err(_) => note("mdns browse thread: timed out".into()),
            }
        }

        match first_err {
            None => Ok(()),
            Some(e) => Err(e),
        }
    }
}

impl Drop for DiscoveryHandle {
    /// Fallback when the node is dropped without `shutdown`: ask the daemon
    /// to exit, don't wait.
    fn drop(&mut self) {
        if self.browse_thread.is_some() {
            let _ = self.daemon.shutdown();
        }
    }
}

/// Run mDNS registration + browsing.
///
/// * Registers our own service so peers can find us.
/// * Browses for other LocalClip services on the network.
/// * Filters discovered services to those whose `group_fp` TXT record matches
///   ours; non-matching peers (other groups on the same LAN) are ignored.
/// * Emits [`DiscoveryEvent`]s through the returned channel.
///
/// Keep the returned [`DiscoveryHandle`] for the node's lifetime and call
/// [`DiscoveryHandle::shutdown`] to stop advertising.
pub fn start(
    device_id: &str,
    device_name: &str,
    platform: &str,
    group_fp: &GroupFingerprint,
    listen_port: u16,
) -> Result<(DiscoveryHandle, mpsc::UnboundedReceiver<DiscoveryEvent>), DiscoveryError> {
    let daemon = ServiceDaemon::new()?;
    // Don't leave a half-started daemon thread behind if a later step fails.
    let fail = |daemon: &ServiceDaemon, e: mdns_sd::Error| {
        let _ = daemon.shutdown();
        DiscoveryError::Mdns(e)
    };
    let our_fp_hex = fingerprint_hex(group_fp);

    // Register ourselves.
    let instance_name = format!("{device_id}");
    let hostname = format!("{device_id}.local.");
    let mut props = HashMap::new();
    props.insert(TXT_DEVICE_ID.to_string(), device_id.to_string());
    props.insert(TXT_DEVICE_NAME.to_string(), device_name.to_string());
    props.insert(TXT_GROUP_FP.to_string(), our_fp_hex.clone());
    props.insert(TXT_VERSION.to_string(), PROTOCOL_VERSION.to_string());
    props.insert(TXT_OS.to_string(), platform.to_string());

    let info = ServiceInfo::new(
        SERVICE_TYPE,
        &instance_name,
        &hostname,
        "",
        listen_port,
        Some(props),
    )
    .map_err(|e| fail(&daemon, e))?
    .enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).map_err(|e| fail(&daemon, e))?;

    // Browse for peers.
    let browser = daemon.browse(SERVICE_TYPE).map_err(|e| fail(&daemon, e))?;
    let (tx, rx) = mpsc::unbounded_channel();
    let our_device_id = device_id.to_string();

    let browse_thread = std::thread::spawn(move || {
        while let Ok(evt) = browser.recv() {
            match evt {
                ServiceEvent::ServiceResolved(info) => {
                    let props = info.get_properties();
                    let their_fp = props
                        .iter()
                        .find(|p| p.key() == TXT_GROUP_FP)
                        .map(|p| p.val_str().to_string());
                    let their_did = props
                        .iter()
                        .find(|p| p.key() == TXT_DEVICE_ID)
                        .map(|p| p.val_str().to_string());
                    let their_name = props
                        .iter()
                        .find(|p| p.key() == TXT_DEVICE_NAME)
                        .map(|p| p.val_str().to_string())
                        .unwrap_or_else(|| "(unknown)".to_string());

                    let Some(their_fp) = their_fp else { continue };
                    let Some(their_did) = their_did else { continue };

                    // Skip our own advertisement and other groups.
                    if their_did == our_device_id {
                        continue;
                    }
                    if their_fp != our_fp_hex {
                        continue;
                    }

                    let version = parse_txt_version(
                        props.iter().find(|p| p.key() == TXT_VERSION).map(|p| p.val_str()),
                    );
                    if version != PROTOCOL_VERSION {
                        let _ = tx.send(DiscoveryEvent::Incompatible {
                            device_id: their_did,
                            device_name: their_name,
                            version,
                        });
                        continue;
                    }
                    let platform = props
                        .iter()
                        .find(|p| p.key() == TXT_OS)
                        .map(|p| p.val_str().to_string())
                        .unwrap_or_default();

                    let addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                    if addrs.is_empty() {
                        continue;
                    }
                    let peer = DiscoveredPeer {
                        device_id: their_did,
                        device_name: their_name,
                        addrs,
                        port: info.get_port(),
                        platform,
                    };
                    let _ = tx.send(DiscoveryEvent::Found(peer));
                }
                ServiceEvent::ServiceRemoved(_ty, full_name) => {
                    // full_name looks like "<instance>._localclip._tcp.local."
                    let did = full_name
                        .split_once('.')
                        .map(|(prefix, _)| prefix.to_string())
                        .unwrap_or(full_name);
                    let _ = tx.send(DiscoveryEvent::Lost { device_id: did });
                }
                _ => {}
            }
        }
    });

    Ok((
        DiscoveryHandle {
            daemon,
            fullname,
            browse_thread: Some(browse_thread),
        },
        rx,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_version_parsing() {
        assert_eq!(parse_txt_version(None), 1);
        assert_eq!(parse_txt_version(Some("1")), 1);
        assert_eq!(parse_txt_version(Some("2")), 2);
        assert_eq!(parse_txt_version(Some(" 2 ")), 2);
        assert_eq!(parse_txt_version(Some("")), 0);
        assert_eq!(parse_txt_version(Some("two")), 0);
        assert_eq!(parse_txt_version(Some(&PROTOCOL_VERSION.to_string())), PROTOCOL_VERSION);
    }
}
