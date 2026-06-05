use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::net::IpAddr;
use thiserror::Error;
use tokio::sync::mpsc;

use crate::crypto::{fingerprint_hex, GroupFingerprint};

/// mDNS service type we advertise and browse for.
pub const SERVICE_TYPE: &str = "_localclip._tcp.local.";

/// Properties keys in our mDNS TXT record.
const TXT_DEVICE_ID: &str = "did";
const TXT_DEVICE_NAME: &str = "name";
const TXT_GROUP_FP: &str = "gfp";
const TXT_VERSION: &str = "v";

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
}

/// An event emitted by the discovery loop.
#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    /// A peer in our group just became visible.
    Found(DiscoveredPeer),
    /// A previously-known peer's mDNS record was removed.
    Lost { device_id: String },
}

/// Run mDNS registration + browsing.
///
/// * Registers our own service so peers can find us.
/// * Browses for other LocalClip services on the network.
/// * Filters discovered services to those whose `group_fp` TXT record matches
///   ours; non-matching peers (other groups on the same LAN) are ignored.
/// * Emits [`DiscoveryEvent`]s through the returned channel.
///
/// The returned `ServiceDaemon` should be kept alive for the program's
/// lifetime; dropping it stops advertising.
pub fn start(
    device_id: &str,
    device_name: &str,
    group_fp: &GroupFingerprint,
    listen_port: u16,
) -> Result<(ServiceDaemon, mpsc::UnboundedReceiver<DiscoveryEvent>), DiscoveryError> {
    let daemon = ServiceDaemon::new()?;
    let our_fp_hex = fingerprint_hex(group_fp);

    // Register ourselves.
    let instance_name = format!("{device_id}");
    let hostname = format!("{device_id}.local.");
    let mut props = HashMap::new();
    props.insert(TXT_DEVICE_ID.to_string(), device_id.to_string());
    props.insert(TXT_DEVICE_NAME.to_string(), device_name.to_string());
    props.insert(TXT_GROUP_FP.to_string(), our_fp_hex.clone());
    props.insert(TXT_VERSION.to_string(), "1".to_string());

    let info = ServiceInfo::new(
        SERVICE_TYPE,
        &instance_name,
        &hostname,
        "",
        listen_port,
        Some(props),
    )?
    .enable_addr_auto();
    daemon.register(info)?;

    // Browse for peers.
    let browser = daemon.browse(SERVICE_TYPE)?;
    let (tx, rx) = mpsc::unbounded_channel();
    let our_device_id = device_id.to_string();

    std::thread::spawn(move || {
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

                    let addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                    if addrs.is_empty() {
                        continue;
                    }
                    let peer = DiscoveredPeer {
                        device_id: their_did,
                        device_name: their_name,
                        addrs,
                        port: info.get_port(),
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

    Ok((daemon, rx))
}
