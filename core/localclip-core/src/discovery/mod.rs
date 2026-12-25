//! LAN discovery (v0.5.0 plan §4.6, M7).
//!
//! Backends register our `_localclip._tcp` service and browse for others:
//! * `mdns` — the `mdns-sd` crate (every platform but iOS);
//! * `dnssd` — the system mDNSResponder through `dns_sd` (iOS; also built on
//!   macOS so its tests run on a Mac);
//! * external — the host discovers (iOS `NWBrowser` fallback) and hands each
//!   result to [`crate::Node::external_peer_found`].
//!
//! All of them turn a TXT record into a [`DiscoveryEvent`] with the same
//! [`classify`]: same-group filter, own-record filter, version check.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;

use crate::crypto::{fingerprint_hex, GroupFingerprint};
use crate::protocol::PROTOCOL_VERSION;

pub mod mdns;
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub mod dnssd;

/// mDNS service type we advertise and browse for (`mdns-sd` form).
pub const SERVICE_TYPE: &str = "_localclip._tcp.local.";
/// The same service type in `dns_sd` / Network.framework form.
pub const SERVICE_TYPE_DNSSD: &str = "_localclip._tcp";

/// Keys of our TXT record.
pub const TXT_DEVICE_ID: &str = "did";
pub const TXT_DEVICE_NAME: &str = "name";
pub const TXT_GROUP_FP: &str = "gfp";
pub const TXT_VERSION: &str = "v";
pub const TXT_OS: &str = "os";

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error("mdns: {0}")]
    Mdns(#[from] mdns_sd::Error),
    #[error("dns_sd: error {0}")]
    DnsSd(i32),
}

/// Which discovery the node runs ([`crate::NodeConfig::discovery`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryMode {
    /// The platform's built-in backend: `dns_sd` on iOS, `mdns-sd` elsewhere.
    #[default]
    Builtin,
    /// The host discovers and advertises; results come in through
    /// [`crate::Node::external_peer_found`] / `external_peer_lost`.
    External,
}

/// A peer discovered on the local network that belongs to our group.
///
/// mDNS reports every interface address the peer advertises (IPv4, IPv6
/// link-local, ULA, VPN ranges, ...), most of which may not be routable from
/// us. We carry them all so the dialer can try each until one connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub device_name: String,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
    /// TXT `os` (empty if the peer didn't advertise it).
    pub platform: String,
}

/// An event emitted by a discovery backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryEvent {
    /// A peer in our group just became visible.
    Found(DiscoveredPeer),
    /// A previously-known peer's record was removed.
    Lost { device_id: String },
    /// A device in our group advertises a different protocol version
    /// (TXT `v` missing counts as 1). It must not be dialed; the UI asks the
    /// user to update it.
    Incompatible {
        device_id: String,
        device_name: String,
        version: u32,
    },
    /// The system refused discovery (iOS local network permission denied,
    /// `kDNSServiceErr_PolicyDenied`).
    Denied,
}

/// Protocol version from a TXT `v` value. Missing means 1 (v1 builds always
/// advertised it, but be lenient); unparsable means 0 (never compatible).
pub fn parse_txt_version(v: Option<&str>) -> u32 {
    match v {
        None => 1,
        Some(s) => s.trim().parse().unwrap_or(0),
    }
}

/// Who we are, for filtering and for our own TXT record.
#[derive(Debug, Clone)]
pub struct LocalIdentity {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    /// Hex group fingerprint.
    pub group_fp: String,
    pub listen_port: u16,
}

impl LocalIdentity {
    pub fn new(device_id: &str, device_name: &str, platform: &str, group_fp: &GroupFingerprint, listen_port: u16) -> Self {
        Self {
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            platform: platform.to_string(),
            group_fp: fingerprint_hex(group_fp),
            listen_port,
        }
    }

    /// Our TXT record, in a fixed key order.
    pub fn txt(&self) -> Vec<(String, String)> {
        vec![
            (TXT_DEVICE_ID.into(), self.device_id.clone()),
            (TXT_DEVICE_NAME.into(), self.device_name.clone()),
            (TXT_GROUP_FP.into(), self.group_fp.clone()),
            (TXT_VERSION.into(), PROTOCOL_VERSION.to_string()),
            (TXT_OS.into(), self.platform.clone()),
        ]
    }
}

/// What a host-side advertiser registers in [`DiscoveryMode::External`]
/// (service instance name, type, port and TXT record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Advertisement {
    pub instance_name: String,
    pub service_type: String,
    pub port: u16,
    pub txt: Vec<(String, String)>,
}

/// One discovery result handed in by the host ([`DiscoveryMode::External`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExternalPeer {
    /// TXT record as key/value pairs.
    pub txt: HashMap<String, String>,
    pub addrs: Vec<IpAddr>,
    pub port: u16,
}

/// Turn a resolved record into an event, or `None` to ignore it: no `did`
/// or `gfp`, our own record, another group, or (for `Found`) no address.
/// Shared by every backend.
pub fn classify(
    me: &LocalIdentity,
    txt: &dyn Fn(&str) -> Option<String>,
    addrs: Vec<IpAddr>,
    port: u16,
) -> Option<DiscoveryEvent> {
    let their_fp = txt(TXT_GROUP_FP)?;
    let their_did = txt(TXT_DEVICE_ID)?;
    if their_did == me.device_id || their_fp != me.group_fp {
        return None;
    }
    let their_name = txt(TXT_DEVICE_NAME).unwrap_or_else(|| "(unknown)".to_string());
    let version = parse_txt_version(txt(TXT_VERSION).as_deref());
    if version != PROTOCOL_VERSION {
        return Some(DiscoveryEvent::Incompatible { device_id: their_did, device_name: their_name, version });
    }
    if addrs.is_empty() {
        return None;
    }
    Some(DiscoveryEvent::Found(DiscoveredPeer {
        device_id: their_did,
        device_name: their_name,
        addrs,
        port,
        platform: txt(TXT_OS).unwrap_or_default(),
    }))
}

/// A running discovery backend. Owns its registration, browse state and
/// threads; [`DiscoveryBackend::shutdown`] stops them deterministically
/// (v0.4.0 plan §4.1).
pub trait DiscoveryBackend: Send + Sync {
    /// Ask peers to re-confirm `device_id`'s record now, so a silently gone
    /// device is reported `Lost` soon. Backends without it do nothing.
    fn verify(&self, _device_id: &str) {}

    /// Unregister, stop browsing and join threads. Each wait is bounded by
    /// `deadline`; errors name the step that failed.
    fn shutdown(self: Box<Self>, deadline: tokio::time::Instant) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
}

pub type EventRx = mpsc::UnboundedReceiver<DiscoveryEvent>;

/// Start the built-in backend for this platform.
pub fn start_builtin(me: LocalIdentity) -> Result<(Box<dyn DiscoveryBackend>, EventRx), DiscoveryError> {
    #[cfg(target_os = "ios")]
    {
        let (b, rx) = dnssd::start(me)?;
        Ok((Box::new(b), rx))
    }
    #[cfg(not(target_os = "ios"))]
    {
        let (b, rx) = mdns::start(&me)?;
        Ok((Box::new(b), rx))
    }
}

/// [`DiscoveryMode::External`]: nothing runs in the core. The sender feeds
/// host results into the node's discovery loop.
pub struct ExternalBackend;

impl DiscoveryBackend for ExternalBackend {
    fn shutdown(self: Box<Self>, _deadline: tokio::time::Instant) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
        Box::pin(async { Ok(()) })
    }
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

    pub(crate) fn me() -> LocalIdentity {
        LocalIdentity {
            device_id: "me".into(),
            device_name: "Me".into(),
            platform: "ios".into(),
            group_fp: "00112233aabbccdd".into(),
            listen_port: 4000,
        }
    }

    fn run(txt: &[(&str, &str)], addrs: Vec<IpAddr>) -> Option<DiscoveryEvent> {
        let map: HashMap<String, String> = txt.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        classify(&me(), &|k| map.get(k).cloned(), addrs, 5000)
    }

    const FP: &str = "00112233aabbccdd";

    /// The fake-event table every backend's records go through.
    #[test]
    fn classify_table() {
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        let found = |name: &str, os: &str| {
            Some(DiscoveryEvent::Found(DiscoveredPeer {
                device_id: "peer".into(),
                device_name: name.into(),
                addrs: vec![ip],
                port: 5000,
                platform: os.into(),
            }))
        };
        // Same group, v2.
        assert_eq!(run(&[("did", "peer"), ("name", "Mac"), ("gfp", FP), ("v", "2"), ("os", "macos")], vec![ip]), found("Mac", "macos"));
        // Missing name / os are tolerated.
        assert_eq!(run(&[("did", "peer"), ("gfp", FP), ("v", "2")], vec![ip]), found("(unknown)", ""));
        // Other group, own record, no did / gfp: ignored.
        assert_eq!(run(&[("did", "peer"), ("gfp", "ffff"), ("v", "2")], vec![ip]), None);
        assert_eq!(run(&[("did", "me"), ("gfp", FP), ("v", "2")], vec![ip]), None);
        assert_eq!(run(&[("gfp", FP), ("v", "2")], vec![ip]), None);
        assert_eq!(run(&[("did", "peer"), ("v", "2")], vec![ip]), None);
        // No address yet: nothing to dial.
        assert_eq!(run(&[("did", "peer"), ("gfp", FP), ("v", "2")], vec![]), None);
        // Other versions: incompatible, even without an address.
        let incompatible = |v| Some(DiscoveryEvent::Incompatible { device_id: "peer".into(), device_name: "Old".into(), version: v });
        assert_eq!(run(&[("did", "peer"), ("name", "Old"), ("gfp", FP)], vec![]), incompatible(1));
        assert_eq!(run(&[("did", "peer"), ("name", "Old"), ("gfp", FP), ("v", "1")], vec![ip]), incompatible(1));
        assert_eq!(run(&[("did", "peer"), ("name", "Old"), ("gfp", FP), ("v", "x")], vec![ip]), incompatible(0));
    }

    #[test]
    fn own_txt_record_round_trips_through_classify() {
        let other = LocalIdentity { device_id: "other".into(), ..me() };
        let map: HashMap<String, String> = other.txt().into_iter().collect();
        let ip: IpAddr = "192.0.2.8".parse().unwrap();
        match classify(&me(), &|k| map.get(k).cloned(), vec![ip], 4000) {
            Some(DiscoveryEvent::Found(p)) => {
                assert_eq!((p.device_id.as_str(), p.device_name.as_str(), p.platform.as_str(), p.port), ("other", "Me", "ios", 4000))
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
