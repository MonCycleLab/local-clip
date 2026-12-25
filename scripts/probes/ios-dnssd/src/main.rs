//! T0 probe ① (docs/v0.5.0/plan.md §11): register and browse `_localclip._tcp`
//! through the system `dns_sd` API, resolve a peer of the same group (TXT
//! `gfp`), look up its IPv4 address with `DNSServiceGetAddrInfo`, then hand
//! that address to a real core node (mDNS off, `add_static_peer`) and sync one
//! text each way.
//!
//! Prints `PROBE <step> <result>` lines only. Never prints addresses, host
//! names, the group code or the group fingerprint.
//!
//! With `--core` (T3) the probe skips its own dns_sd code and starts the node
//! with built-in discovery instead: built for iOS that is the core's `dns_sd`
//! backend, which must find, dial and sync with the peer on its own.
//!
//! Usage: localclip-probe-dnssd [--core] <group-code> <peer-device-id> [timeout-seconds]
//! Exit code 0 = every step passed.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use localclip_core::{crypto, ClipPayload, Node, NodeConfig, NodeEvent};

// ---- dns_sd.h (only what the probe uses) --------------------------------

type DNSServiceRef = *mut c_void;
type DNSServiceFlags = u32;
type DNSServiceErrorType = i32;

const K_DNS_SERVICE_FLAGS_ADD: DNSServiceFlags = 0x2;
const K_DNS_SERVICE_PROTOCOL_IPV4: u32 = 0x01;
const K_DNS_SERVICE_ERR_POLICY_DENIED: DNSServiceErrorType = -65570;

type RegisterReply = extern "C" fn(
    DNSServiceRef, DNSServiceFlags, DNSServiceErrorType,
    *const c_char, *const c_char, *const c_char, *mut c_void,
);
type BrowseReply = extern "C" fn(
    DNSServiceRef, DNSServiceFlags, u32, DNSServiceErrorType,
    *const c_char, *const c_char, *const c_char, *mut c_void,
);
type ResolveReply = extern "C" fn(
    DNSServiceRef, DNSServiceFlags, u32, DNSServiceErrorType,
    *const c_char, *const c_char, u16, u16, *const u8, *mut c_void,
);
type AddrInfoReply = extern "C" fn(
    DNSServiceRef, DNSServiceFlags, u32, DNSServiceErrorType,
    *const c_char, *const libc::sockaddr, u32, *mut c_void,
);

extern "C" {
    fn DNSServiceRegister(
        sd: *mut DNSServiceRef, flags: DNSServiceFlags, iface: u32,
        name: *const c_char, regtype: *const c_char, domain: *const c_char,
        host: *const c_char, port_be: u16, txt_len: u16, txt: *const c_void,
        cb: RegisterReply, ctx: *mut c_void,
    ) -> DNSServiceErrorType;
    fn DNSServiceBrowse(
        sd: *mut DNSServiceRef, flags: DNSServiceFlags, iface: u32,
        regtype: *const c_char, domain: *const c_char, cb: BrowseReply, ctx: *mut c_void,
    ) -> DNSServiceErrorType;
    fn DNSServiceResolve(
        sd: *mut DNSServiceRef, flags: DNSServiceFlags, iface: u32,
        name: *const c_char, regtype: *const c_char, domain: *const c_char,
        cb: ResolveReply, ctx: *mut c_void,
    ) -> DNSServiceErrorType;
    fn DNSServiceGetAddrInfo(
        sd: *mut DNSServiceRef, flags: DNSServiceFlags, iface: u32, protocol: u32,
        hostname: *const c_char, cb: AddrInfoReply, ctx: *mut c_void,
    ) -> DNSServiceErrorType;
    fn DNSServiceRefSockFD(sd: DNSServiceRef) -> i32;
    fn DNSServiceProcessResult(sd: DNSServiceRef) -> DNSServiceErrorType;
    fn DNSServiceRefDeallocate(sd: DNSServiceRef);
}

// ---- callbacks -> events ------------------------------------------------

enum Ev {
    Registered(DNSServiceErrorType),
    Found { iface: u32, name: String, regtype: String, domain: String },
    BrowseErr(DNSServiceErrorType),
    Resolved { iface: u32, host: String, port: u16, txt: HashMap<String, String> },
    ResolveErr(DNSServiceErrorType),
    Addr(Option<SocketAddr>),
    AddrErr(DNSServiceErrorType),
}

struct Ctx {
    tx: mpsc::Sender<Ev>,
}

unsafe fn s(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

fn ctx<'a>(p: *mut c_void) -> &'a Ctx {
    unsafe { &*(p as *const Ctx) }
}

extern "C" fn on_register(
    _: DNSServiceRef, _: DNSServiceFlags, err: DNSServiceErrorType,
    _: *const c_char, _: *const c_char, _: *const c_char, c: *mut c_void,
) {
    let _ = ctx(c).tx.send(Ev::Registered(err));
}

extern "C" fn on_browse(
    _: DNSServiceRef, flags: DNSServiceFlags, iface: u32, err: DNSServiceErrorType,
    name: *const c_char, regtype: *const c_char, domain: *const c_char, c: *mut c_void,
) {
    let tx = &ctx(c).tx;
    if err != 0 {
        let _ = tx.send(Ev::BrowseErr(err));
    } else if flags & K_DNS_SERVICE_FLAGS_ADD != 0 {
        let _ = tx.send(unsafe {
            Ev::Found { iface, name: s(name), regtype: s(regtype), domain: s(domain) }
        });
    }
}

/// TXT record bytes: a run of length-prefixed `key=value` strings.
fn parse_txt(raw: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < raw.len() {
        let n = raw[i] as usize;
        let end = (i + 1 + n).min(raw.len());
        let item = String::from_utf8_lossy(&raw[i + 1..end]).into_owned();
        if let Some((k, v)) = item.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
        i = end;
    }
    out
}

fn build_txt(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in pairs {
        let item = format!("{k}={v}");
        out.push(item.len() as u8);
        out.extend_from_slice(item.as_bytes());
    }
    out
}

extern "C" fn on_resolve(
    _: DNSServiceRef, _: DNSServiceFlags, iface: u32, err: DNSServiceErrorType,
    _: *const c_char, host: *const c_char, port_be: u16, txt_len: u16, txt: *const u8,
    c: *mut c_void,
) {
    let tx = &ctx(c).tx;
    if err != 0 {
        let _ = tx.send(Ev::ResolveErr(err));
        return;
    }
    let raw = if txt.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(txt, txt_len as usize) } };
    let _ = tx.send(Ev::Resolved {
        iface,
        host: unsafe { s(host) },
        port: u16::from_be(port_be),
        txt: parse_txt(raw),
    });
}

extern "C" fn on_addr(
    _: DNSServiceRef, _: DNSServiceFlags, _: u32, err: DNSServiceErrorType,
    _: *const c_char, addr: *const libc::sockaddr, _: u32, c: *mut c_void,
) {
    let tx = &ctx(c).tx;
    if err != 0 {
        let _ = tx.send(Ev::AddrErr(err));
        return;
    }
    let sa = unsafe {
        if !addr.is_null() && (*addr).sa_family as i32 == libc::AF_INET {
            let sin = &*(addr as *const libc::sockaddr_in);
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))), 0))
        } else {
            None
        }
    };
    let _ = tx.send(Ev::Addr(sa));
}

// ---- main ---------------------------------------------------------------

fn probe(step: &str, result: impl std::fmt::Display) {
    println!("PROBE {step} {result}");
}

fn err_name(e: DNSServiceErrorType) -> String {
    if e == K_DNS_SERVICE_ERR_POLICY_DENIED { "PolicyDenied".into() } else { format!("err {e}") }
}

fn main() {
    let core_mode = std::env::args().any(|a| a == "--core");
    let args: Vec<String> = std::env::args().filter(|a| a != "--core").collect();
    let code = args.get(1).cloned().unwrap_or_default();
    let peer_id = args.get(2).cloned().unwrap_or_default();
    let timeout = Duration::from_secs(args.get(3).and_then(|t| t.parse().ok()).unwrap_or(20));
    let deadline = Instant::now() + timeout;
    if code.is_empty() || peer_id.is_empty() {
        eprintln!("usage: localclip-probe-dnssd <group-code> <peer-device-id> [timeout-seconds]");
        std::process::exit(2);
    }
    let our_fp = crypto::fingerprint_hex(&crypto::group_fingerprint(
        &crypto::derive_psk(&code).expect("group code"),
    ));
    let device_id = format!("ios-probe-{}", std::process::id());

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    if !core_mode {
        localclip_core::node::test_support_disable_mdns();
    }
    let (node, mut events) = rt
        .block_on(Node::start(NodeConfig {
            device_id: device_id.clone(),
            device_name: "ios-probe".into(),
            group_code: code.clone(),
            listen_port: 0,
            blocked_device_ids: Vec::new(),
            platform: Some("ios".into()),
            app_version: "0.5.0-probe".into(),
            paused: false,
            dial_all: false,
            discovery: localclip_core::DiscoveryMode::Builtin,
        }))
        .expect("node start");
    probe("node_start", if core_mode { "ok builtin-discovery" } else { "ok" });

    let refs = if core_mode { Vec::new() } else {
    let (tx, rx) = mpsc::channel();
    let context = Box::into_raw(Box::new(Ctx { tx })) as *mut c_void;
    let regtype = CString::new("_localclip._tcp").unwrap();
    let domain = CString::new("local.").unwrap();
    let mut refs: Vec<DNSServiceRef> = Vec::new();

    // Register ourselves with the node's real port and the same TXT keys the
    // mdns-sd backend uses.
    let txt = build_txt(&[
        ("did", &device_id), ("name", "ios-probe"), ("gfp", &our_fp),
        ("v", &localclip_core::protocol::PROTOCOL_VERSION.to_string()), ("os", "ios"),
    ]);
    let cname = CString::new(device_id.clone()).unwrap();
    let mut r: DNSServiceRef = std::ptr::null_mut();
    let e = unsafe {
        DNSServiceRegister(&mut r, 0, 0, cname.as_ptr(), regtype.as_ptr(), std::ptr::null(),
            std::ptr::null(), node.listen_port().to_be(), txt.len() as u16,
            txt.as_ptr() as *const c_void, on_register, context)
    };
    if e != 0 { probe("register_call", err_name(e)); std::process::exit(1); }
    refs.push(r);

    let mut b: DNSServiceRef = std::ptr::null_mut();
    let e = unsafe { DNSServiceBrowse(&mut b, 0, 0, regtype.as_ptr(), domain.as_ptr(), on_browse, context) };
    if e != 0 { probe("browse_call", err_name(e)); std::process::exit(1); }
    refs.push(b);

    let mut peer_addr: Option<SocketAddr> = None;
    let mut pending_port = 0u16;
    let mut resolving: HashMap<String, ()> = HashMap::new();
    let mut registered = false;
    while Instant::now() < deadline && (peer_addr.is_none() || !registered) {
        // Poll every ref's socket; process the ready ones.
        let mut fds: Vec<libc::pollfd> = refs.iter()
            .map(|r| libc::pollfd { fd: unsafe { DNSServiceRefSockFD(*r) }, events: libc::POLLIN, revents: 0 })
            .collect();
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 200) };
        if n > 0 {
            for (i, fd) in fds.iter().enumerate() {
                if fd.revents & libc::POLLIN != 0 {
                    let e = unsafe { DNSServiceProcessResult(refs[i]) };
                    if e != 0 { probe("process_result", err_name(e)); }
                }
            }
        }
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Ev::Registered(0) => { registered = true; probe("register", "ok"); }
                Ev::Registered(e) => { probe("register", err_name(e)); std::process::exit(1); }
                Ev::BrowseErr(e) => { probe("browse", err_name(e)); std::process::exit(1); }
                Ev::Found { iface, name, regtype, domain } => {
                    // Only the peer this run started: stale instances of
                    // earlier runs may still be cached.
                    if name != peer_id || resolving.contains_key(&name) { continue; }
                    probe("browse_iface", if iface == 1 { "loopback" } else { "other" });
                    probe("browse_found", "a _localclip._tcp instance");
                    resolving.insert(name.clone(), ());
                    let (n, t, d) = (CString::new(name).unwrap(), CString::new(regtype).unwrap(), CString::new(domain).unwrap());
                    let mut rr: DNSServiceRef = std::ptr::null_mut();
                    let e = unsafe { DNSServiceResolve(&mut rr, 0, 0, n.as_ptr(), t.as_ptr(), d.as_ptr(), on_resolve, context) };
                    if e == 0 { refs.push(rr); } else { probe("resolve_call", err_name(e)); }
                }
                Ev::ResolveErr(e) => probe("resolve", err_name(e)),
                Ev::Resolved { iface: _, host, port, txt } => {
                    let same_group = txt.get("gfp").map(|g| g == &our_fp).unwrap_or(false);
                    probe("resolve", format!(
                        "ok txt_keys={:?} v={} os={} same_group={same_group}",
                        { let mut k: Vec<_> = txt.keys().cloned().collect(); k.sort(); k },
                        txt.get("v").map(String::as_str).unwrap_or("-"),
                        txt.get("os").map(String::as_str).unwrap_or("-"),
                    ));
                    if !same_group || pending_port != 0 { continue; }
                    pending_port = port;
                    let h = CString::new(host).unwrap();
                    let mut ar: DNSServiceRef = std::ptr::null_mut();
                    let e = unsafe { DNSServiceGetAddrInfo(&mut ar, 0, 0, K_DNS_SERVICE_PROTOCOL_IPV4, h.as_ptr(), on_addr, context) };
                    if e == 0 { refs.push(ar); } else { probe("addrinfo_call", err_name(e)); }
                }
                Ev::AddrErr(e) => probe("addrinfo", err_name(e)),
                Ev::Addr(Some(mut a)) if peer_addr.is_none() => {
                    a.set_port(pending_port);
                    probe("addrinfo", "ok ipv4");
                    peer_addr = Some(a);
                }
                Ev::Addr(_) => {}
            }
        }
    }
    let Some(addr) = peer_addr else {
        probe("discover", "FAIL timeout");
        std::process::exit(1);
    };

    // Hand the dns_sd result to the core and sync one text each way.
    {
        let _rt = rt.enter(); // add_static_peer spawns the dial task
        node.add_static_peer(addr);
    }
    refs
    };
    let ok = rt.block_on(async {
        let left = deadline.saturating_duration_since(Instant::now());
        tokio::time::timeout(left, async {
            let mut online = false;
            let mut sent = false;
            loop {
                match events.recv().await {
                    Some(NodeEvent::PeerOnline(_)) if !online => {
                        online = true;
                        probe("peer_online", "ok");
                        match node.broadcast_text("t0-from-ios-sim".into()).await {
                            Ok(()) => { sent = true; probe("send", "ok"); }
                            Err(e) => probe("send", format!("FAIL {e}")),
                        }
                    }
                    Some(NodeEvent::ClipReceived { payload: ClipPayload::Text { text }, .. }) => {
                        probe("receive", if text == "t0-from-host" { "ok" } else { "unexpected text" });
                        if text == "t0-from-host" { return sent; }
                    }
                    Some(_) => {}
                    None => return false,
                }
            }
        })
        .await
        .unwrap_or_else(|_| { probe("sync", "FAIL timeout"); false })
    });

    for r in refs { unsafe { DNSServiceRefDeallocate(r) }; }
    let _ = rt.block_on(node.shutdown());
    probe("result", if ok { "PASS" } else { "FAIL" });
    std::process::exit(if ok { 0 } else { 1 });
}
