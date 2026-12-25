//! Network monitor (plan §7.4, D13). The core doesn't watch the network; we
//! sample interfaces every 2 s and restart the node when the usable LAN
//! changes.
//!
//! Usable LAN = at least one interface that
//! 1. is Wi-Fi or Ethernet,
//! 2. has a non-link-local IPv4 or IPv6 address,
//! 3. isn't a virtual adapter by name (macOS) or by description / friendly
//!    name (Windows), and
//! 4. on Windows, is operationally up. macOS doesn't report link state
//!    reliably (T0); there the system removes the address when the link
//!    goes, so rule 2 covers it.
//!
//! No usable LAN: stop the node now (status `no_network`). Usable again, or
//! the set of usable interfaces / addresses changed: wait 2 s, and if the
//! new state holds, restart the node. A failed sample keeps the last state.

use std::net::IpAddr;
use std::time::{Duration, Instant};

pub const SAMPLE: Duration = Duration::from_secs(2);
pub const DEBOUNCE: Duration = Duration::from_secs(2);

/// macOS: interface name prefixes of virtual adapters.
pub const MAC_VIRTUAL_PREFIXES: &[&str] =
    &["utun", "bridge", "awdl", "llw", "anpi", "ap", "gif", "stf", "vmenet"];
/// Windows: substrings (case-insensitive) of description / friendly name.
pub const WIN_VIRTUAL_HINTS: &[&str] = &[
    "Hyper-V",
    "Virtual",
    "vEthernet",
    "VPN",
    "TAP",
    "WireGuard",
    "Tailscale",
    "ZeroTier",
    "VMware",
    "VirtualBox",
    "Bluetooth",
    "Wi-Fi Direct",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wifi,
    Ethernet,
    Other,
}

/// What we look at of one interface (from `netdev`, or test data).
#[derive(Debug, Clone)]
pub struct Iface {
    pub index: u32,
    pub name: String,
    pub friendly: String,
    pub description: String,
    pub kind: Kind,
    pub oper_up: bool,
    pub addrs: Vec<IpAddr>,
}

fn routable(a: &IpAddr) -> bool {
    match a {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_loopback() && !v4.is_unspecified(),
        IpAddr::V6(v6) => {
            (v6.segments()[0] & 0xffc0) != 0xfe80 && !v6.is_loopback() && !v6.is_unspecified()
        }
    }
}

pub fn is_virtual(i: &Iface, os: Os) -> bool {
    match os {
        Os::Mac => MAC_VIRTUAL_PREFIXES.iter().any(|p| i.name.starts_with(p)),
        Os::Windows => {
            let hay = format!("{}\n{}", i.description, i.friendly).to_lowercase();
            WIN_VIRTUAL_HINTS.iter().any(|h| hay.contains(&h.to_lowercase()))
        }
    }
}

pub fn usable(i: &Iface, os: Os) -> bool {
    matches!(i.kind, Kind::Wifi | Kind::Ethernet)
        && i.addrs.iter().any(routable)
        && !is_virtual(i, os)
        && (os == Os::Mac || i.oper_up)
}

/// Usable interfaces with their routable addresses, sorted. Empty = no LAN.
///
/// An interface with IPv4 is keyed by its IPv4 addresses only: macOS keeps
/// several temporary (privacy) IPv6 addresses that rotate on their own, and
/// each rotation would restart the node for nothing. IPv6-only interfaces
/// are keyed by their IPv6 addresses.
pub fn signature(ifaces: &[Iface], os: Os) -> Vec<String> {
    let mut sig: Vec<String> = ifaces
        .iter()
        .filter(|i| usable(i, os))
        .map(|i| {
            let has_v4 = i.addrs.iter().any(|a| a.is_ipv4() && routable(a));
            let mut a: Vec<String> = i
                .addrs
                .iter()
                .filter(|a| routable(a) && (a.is_ipv4() || !has_v4))
                .map(|a| a.to_string())
                .collect();
            a.sort();
            format!("{}#{}:{:?}:{}", i.name, i.index, i.kind, a.join(","))
        })
        .collect();
    sig.sort();
    sig
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    /// No usable LAN: stop the node.
    Down,
    /// Usable LAN again or changed, and it held for the debounce: restart.
    Restart,
}

/// The decision part, fed one sample at a time.
#[derive(Debug, Default)]
pub struct Monitor {
    /// Last state acted on; `None` before the first good sample.
    current: Option<Vec<String>>,
    /// A new usable state waiting out the debounce.
    pending: Option<(Vec<String>, Instant)>,
}

impl Monitor {
    /// `sample = None`: sampling failed, keep the last state.
    pub fn step(&mut self, sample: Option<Vec<String>>, now: Instant) -> Action {
        let Some(sig) = sample else { return Action::None };
        let first = self.current.is_none();
        if sig.is_empty() {
            self.pending = None;
            let was_up = self.current.as_ref().is_some_and(|c| !c.is_empty());
            self.current = Some(sig);
            return if was_up || first { Action::Down } else { Action::None };
        }
        if first {
            // Started with a LAN: the node is starting anyway.
            self.current = Some(sig);
            return Action::None;
        }
        if self.current.as_ref() == Some(&sig) {
            self.pending = None;
            return Action::None;
        }
        match &self.pending {
            Some((p, since)) if *p == sig => {
                if now.saturating_duration_since(*since) >= DEBOUNCE {
                    self.pending = None;
                    self.current = Some(sig);
                    Action::Restart
                } else {
                    Action::None
                }
            }
            _ => {
                self.pending = Some((sig, now));
                Action::None
            }
        }
    }
}

// ---- netdev -------------------------------------------------------------

pub const OS: Os = if cfg!(windows) { Os::Windows } else { Os::Mac };

/// `None` when the sample looks broken (no interfaces at all, not even
/// loopback): treated as "don't know", not as "no network".
pub fn sample() -> Option<Vec<Iface>> {
    use netdev::interface::state::OperState;
    use netdev::interface::types::InterfaceType;
    let raw = netdev::get_interfaces();
    if raw.is_empty() {
        return None;
    }
    Some(
        raw.into_iter()
            .map(|i| Iface {
                index: i.index,
                kind: match i.if_type {
                    InterfaceType::Wireless80211 => Kind::Wifi,
                    InterfaceType::Ethernet => Kind::Ethernet,
                    _ => Kind::Other,
                },
                oper_up: i.oper_state == OperState::Up,
                addrs: i
                    .ipv4
                    .iter()
                    .map(|n| IpAddr::V4(n.addr()))
                    .chain(i.ipv6.iter().map(|n| IpAddr::V6(n.addr())))
                    .collect(),
                friendly: i.friendly_name.unwrap_or_default(),
                description: i.description.unwrap_or_default(),
                name: i.name,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(name: &str, kind: Kind, addrs: &[&str]) -> Iface {
        Iface {
            index: 1,
            name: name.into(),
            friendly: String::new(),
            description: String::new(),
            kind,
            oper_up: true,
            addrs: addrs.iter().map(|a| a.parse().unwrap()).collect(),
        }
    }
    fn win(name: &str, desc: &str, kind: Kind, up: bool, addrs: &[&str]) -> Iface {
        Iface { friendly: name.into(), description: desc.into(), oper_up: up, ..iface(name, kind, addrs) }
    }

    /// Interface list shaped like a real Mac with Wi-Fi in use (addresses
    /// replaced by documentation ranges): only en1 (Wi-Fi) is usable;
    /// unplugged Ethernet ports report up but have no IPv4.
    #[test]
    fn mac_with_wifi() {
        let ifs = vec![
            iface("lo0", Kind::Other, &["127.0.0.1", "::1"]),
            iface("en0", Kind::Ethernet, &[]),
            Iface { friendly: "Wi-Fi".into(), ..iface("en1", Kind::Wifi, &["192.0.2.199", "fe80::1"]) },
            iface("en2", Kind::Ethernet, &[]),
            iface("en5", Kind::Ethernet, &["fe80::aa:bb"]),
            iface("bridge0", Kind::Other, &[]),
            iface("anpi0", Kind::Ethernet, &["fe80::cc"]),
            iface("awdl0", Kind::Other, &["fe80::dd"]),
            iface("llw0", Kind::Other, &["fe80::ee"]),
            iface("utun0", Kind::Other, &["198.51.100.18"]),
            iface("utun4", Kind::Ethernet, &["203.0.113.2"]),
            iface("ap1", Kind::Wifi, &["198.51.100.1"]),
        ];
        let sig = signature(&ifs, Os::Mac);
        assert_eq!(sig.len(), 1, "{sig:?}");
        assert!(sig[0].starts_with("en1#"));
        // macOS ignores oper_state (T0: not reliable).
        let mut down = ifs[2].clone();
        down.oper_up = false;
        assert!(usable(&down, Os::Mac));
    }

    /// T0 ③, macos-latest runner: en0 (VM Ethernet) usable, utun/anpi not.
    #[test]
    fn t0_macos_runner() {
        let ifs = vec![
            iface("en0", Kind::Ethernet, &["203.0.113.4"]),
            iface("utun0", Kind::Other, &["fe80::1"]),
            iface("anpi0", Kind::Ethernet, &["fe80::2"]),
        ];
        assert_eq!(signature(&ifs, Os::Mac).len(), 1);
    }

    /// T0 ③, windows-latest runner: both adapters are Hyper-V, type
    /// Ethernet and up; only the description tells them apart. No LAN.
    #[test]
    fn t0_windows_runner() {
        let ifs = vec![
            win("Ethernet 3", "Microsoft Hyper-V Network Adapter #3", Kind::Ethernet, true, &["203.0.113.5"]),
            win("vEthernet (nat)", "Hyper-V Virtual Ethernet Adapter", Kind::Ethernet, true, &["203.0.113.21"]),
            win("Loopback Pseudo-Interface 1", "Software Loopback Interface 1", Kind::Other, true, &["127.0.0.1"]),
        ];
        assert!(signature(&ifs, Os::Windows).is_empty());
    }

    #[test]
    fn windows_rules() {
        let real = win("Wi-Fi", "Intel(R) Wi-Fi 6 AX201 160MHz", Kind::Wifi, true, &["192.0.2.20"]);
        assert!(usable(&real, Os::Windows));
        // Unplugged / disconnected: OperStatus down.
        assert!(!usable(&Iface { oper_up: false, ..real.clone() }, Os::Windows));
        // Link-local only (169.254 / fe80): no LAN.
        let ll = win("Ethernet", "Realtek PCIe GbE", Kind::Ethernet, true, &["169.254.10.2", "fe80::5"]);
        assert!(!usable(&ll, Os::Windows));
        // Global IPv6 alone is enough.
        let v6 = win("Ethernet", "Realtek PCIe GbE", Kind::Ethernet, true, &["2001:db8::1"]);
        assert!(usable(&v6, Os::Windows));
        for desc in [
            "TAP-Windows Adapter V9",
            "WireGuard Tunnel",
            "Tailscale Tunnel",
            "ZeroTier Virtual Port",
            "VMware Virtual Ethernet Adapter for VMnet8",
            "VirtualBox Host-Only Ethernet Adapter",
            "Bluetooth Device (Personal Area Network)",
            "Microsoft Wi-Fi Direct Virtual Adapter",
            "Some vpn client",
        ] {
            let i = win("Ethernet 2", desc, Kind::Ethernet, true, &["203.0.113.8"]);
            assert!(!usable(&i, Os::Windows), "{desc}");
        }
        // Friendly name counts too.
        let i = win("vEthernet (Default Switch)", "Ethernet adapter", Kind::Ethernet, true, &["203.0.113.17"]);
        assert!(!usable(&i, Os::Windows));
    }

    #[test]
    fn signature_changes_with_address_and_interface() {
        let a = vec![iface("en1", Kind::Wifi, &["192.0.2.2"])];
        let b = vec![iface("en1", Kind::Wifi, &["192.0.2.3"])];
        let c = vec![Iface { index: 7, ..iface("en0", Kind::Ethernet, &["192.0.2.2"]) }];
        assert_ne!(signature(&a, Os::Mac), signature(&b, Os::Mac));
        assert_ne!(signature(&a, Os::Mac), signature(&c, Os::Mac));
        // Link-local churn doesn't count.
        let d = vec![iface("en1", Kind::Wifi, &["192.0.2.2", "fe80::9"])];
        assert_eq!(signature(&a, Os::Mac), signature(&d, Os::Mac));
        // Nor do rotating IPv6 privacy addresses next to IPv4.
        let e = vec![iface("en1", Kind::Wifi, &["192.0.2.2", "2001:db8::1:2"])];
        let f = vec![iface("en1", Kind::Wifi, &["192.0.2.2", "2001:db8::9:9", "2001:db8::7"])];
        assert_eq!(signature(&e, Os::Mac), signature(&f, Os::Mac));
        // IPv6-only: the IPv6 addresses are the key.
        let g = vec![iface("en1", Kind::Wifi, &["2001:db8::1:2"])];
        let h = vec![iface("en1", Kind::Wifi, &["2001:db8::9:9"])];
        assert_ne!(signature(&g, Os::Mac), signature(&h, Os::Mac));
    }

    #[test]
    fn monitor_down_now_up_after_debounce() {
        let t = Instant::now();
        let s = |n: u64| t + Duration::from_secs(n);
        let lan = vec!["en1#1:Wifi:192.0.2.2".to_string()];
        let lan2 = vec!["en1#1:Wifi:198.51.100.9".to_string()];
        let mut m = Monitor::default();
        assert_eq!(m.step(Some(lan.clone()), s(0)), Action::None);
        assert_eq!(m.step(Some(lan.clone()), s(2)), Action::None);
        // Wi-Fi off: down at once, once.
        assert_eq!(m.step(Some(vec![]), s(4)), Action::Down);
        assert_eq!(m.step(Some(vec![]), s(6)), Action::None);
        // A failed sample changes nothing.
        assert_eq!(m.step(None, s(7)), Action::None);
        // Back: restart only after it held for 2 s.
        assert_eq!(m.step(Some(lan.clone()), s(8)), Action::None);
        assert_eq!(m.step(Some(lan.clone()), s(10)), Action::Restart);
        assert_eq!(m.step(Some(lan.clone()), s(12)), Action::None);
        // DHCP gave a new address: restart after the debounce.
        assert_eq!(m.step(Some(lan2.clone()), s(14)), Action::None);
        assert_eq!(m.step(Some(lan2.clone()), s(16)), Action::Restart);
        // A blip that goes back within the debounce: nothing.
        assert_eq!(m.step(Some(lan.clone()), s(18)), Action::None);
        assert_eq!(m.step(Some(lan2.clone()), s(19)), Action::None);
        assert_eq!(m.step(Some(lan2.clone()), s(22)), Action::None);
    }

    #[test]
    fn monitor_starting_without_lan_goes_down() {
        let mut m = Monitor::default();
        let t = Instant::now();
        assert_eq!(m.step(None, t), Action::None);
        assert_eq!(m.step(Some(vec![]), t), Action::Down);
    }

    /// Prints this machine's interfaces and the verdict (`RUST_LOG` not
    /// needed): `cargo test -- --ignored print_interfaces --nocapture`.
    #[test]
    #[ignore]
    fn print_interfaces() {
        for i in sample().unwrap() {
            println!("{:<10} {:?} up={} usable={} virtual={} {:?} {:?} {:?}", i.name, i.kind, i.oper_up, usable(&i, OS), is_virtual(&i, OS), i.friendly, i.description, i.addrs);
        }
        println!("signature: {:?}", signature(&sample().unwrap(), OS));
    }
}
