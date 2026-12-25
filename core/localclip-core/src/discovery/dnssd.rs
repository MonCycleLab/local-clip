//! `dns_sd` backend (v0.5.0 plan §4.6, M7): register and browse through the
//! system mDNSResponder. The built-in backend on iOS, where sending and
//! receiving multicast ourselves needs an extra entitlement; built on macOS
//! too so its tests run on a Mac.
//!
//! One background thread owns every `DNSServiceRef`: it polls their sockets
//! plus a stop pipe and runs `DNSServiceProcessResult`. Callbacks only record
//! what happened; a [`Tracker`] (pure, unit-tested with fake events) turns
//! that into resolve / address lookups and [`DiscoveryEvent`]s.
//!
//! Learned in the T0 probe: browse results show up on the loopback interface
//! first, and `DNSServiceGetAddrInfo` pinned to that interface never answers.
//! Resolve and address lookups therefore use interface 0 (any).

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::pin::Pin;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use super::{classify, DiscoveryBackend, DiscoveryError, DiscoveryEvent, LocalIdentity, SERVICE_TYPE_DNSSD};

// ---- dns_sd.h (the part we use) ------------------------------------------

type SdRef = *mut c_void;
type Flags = u32;
type ErrType = i32;

const FLAGS_ADD: Flags = 0x2;
const PROTOCOL_IPV4_IPV6: u32 = 0x03;
/// `kDNSServiceErr_PolicyDenied`: local network permission denied.
pub const ERR_POLICY_DENIED: ErrType = -65570;

type RegisterReply = extern "C" fn(SdRef, Flags, ErrType, *const c_char, *const c_char, *const c_char, *mut c_void);
type BrowseReply = extern "C" fn(SdRef, Flags, u32, ErrType, *const c_char, *const c_char, *const c_char, *mut c_void);
type ResolveReply =
    extern "C" fn(SdRef, Flags, u32, ErrType, *const c_char, *const c_char, u16, u16, *const u8, *mut c_void);
type AddrInfoReply =
    extern "C" fn(SdRef, Flags, u32, ErrType, *const c_char, *const libc::sockaddr, u32, *mut c_void);

extern "C" {
    fn DNSServiceRegister(
        sd: *mut SdRef, flags: Flags, iface: u32, name: *const c_char, regtype: *const c_char,
        domain: *const c_char, host: *const c_char, port_be: u16, txt_len: u16, txt: *const c_void,
        cb: RegisterReply, ctx: *mut c_void,
    ) -> ErrType;
    fn DNSServiceBrowse(
        sd: *mut SdRef, flags: Flags, iface: u32, regtype: *const c_char, domain: *const c_char,
        cb: BrowseReply, ctx: *mut c_void,
    ) -> ErrType;
    fn DNSServiceResolve(
        sd: *mut SdRef, flags: Flags, iface: u32, name: *const c_char, regtype: *const c_char,
        domain: *const c_char, cb: ResolveReply, ctx: *mut c_void,
    ) -> ErrType;
    fn DNSServiceGetAddrInfo(
        sd: *mut SdRef, flags: Flags, iface: u32, protocol: u32, hostname: *const c_char,
        cb: AddrInfoReply, ctx: *mut c_void,
    ) -> ErrType;
    fn DNSServiceRefSockFD(sd: SdRef) -> i32;
    fn DNSServiceProcessResult(sd: SdRef) -> ErrType;
    fn DNSServiceRefDeallocate(sd: SdRef);
}

// ---- tracker: callbacks -> lookups and events (pure) ---------------------

/// What the callbacks observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Observed {
    BrowseAdd { name: String },
    BrowseRemove { name: String },
    Resolved { name: String, host: String, port: u16, txt: HashMap<String, String> },
    Addr { name: String, add: bool, ip: IpAddr },
    Error { code: ErrType },
}

/// What the loop must do in response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Resolve { name: String },
    /// (Re)start the address lookup for `name`'s host.
    LookUp { name: String, host: String },
    /// Stop every lookup of `name`.
    Forget { name: String },
    Emit(DiscoveryEvent),
}

#[derive(Default)]
struct Instance {
    /// Interfaces the browse currently reports it on.
    seen_on: u32,
    host: String,
    port: u16,
    txt: HashMap<String, String>,
    addrs: Vec<IpAddr>,
    last: Option<DiscoveryEvent>,
}

pub(crate) struct Tracker {
    me: LocalIdentity,
    instances: HashMap<String, Instance>,
    denied: bool,
}

impl Tracker {
    pub fn new(me: LocalIdentity) -> Self {
        Self { me, instances: HashMap::new(), denied: false }
    }

    pub fn observe(&mut self, o: Observed) -> Vec<Action> {
        match o {
            Observed::BrowseAdd { name } => {
                if name == self.me.device_id {
                    return vec![];
                }
                let inst = self.instances.entry(name.clone()).or_default();
                inst.seen_on += 1;
                if inst.seen_on == 1 {
                    vec![Action::Resolve { name }]
                } else {
                    vec![]
                }
            }
            Observed::BrowseRemove { name } => {
                let Some(inst) = self.instances.get_mut(&name) else { return vec![] };
                inst.seen_on = inst.seen_on.saturating_sub(1);
                if inst.seen_on > 0 {
                    return vec![];
                }
                let inst = self.instances.remove(&name).expect("present");
                let mut out = vec![Action::Forget { name: name.clone() }];
                if inst.last.is_some() {
                    let device_id = inst.txt.get(super::TXT_DEVICE_ID).cloned().unwrap_or(name);
                    out.push(Action::Emit(DiscoveryEvent::Lost { device_id }));
                }
                out
            }
            Observed::Resolved { name, host, port, txt } => {
                let Some(inst) = self.instances.get_mut(&name) else { return vec![] };
                let mut out = vec![];
                if inst.host != host {
                    inst.host = host.clone();
                    inst.addrs.clear();
                    out.push(Action::LookUp { name: name.clone(), host });
                }
                inst.port = port;
                inst.txt = txt;
                out.extend(self.evaluate(&name));
                out
            }
            Observed::Addr { name, add, ip } => {
                let Some(inst) = self.instances.get_mut(&name) else { return vec![] };
                if add {
                    if !inst.addrs.contains(&ip) {
                        inst.addrs.push(ip);
                    }
                } else {
                    inst.addrs.retain(|a| *a != ip);
                }
                self.evaluate(&name).into_iter().collect()
            }
            Observed::Error { code } if code == ERR_POLICY_DENIED => {
                if self.denied {
                    vec![]
                } else {
                    self.denied = true;
                    vec![Action::Emit(DiscoveryEvent::Denied)]
                }
            }
            Observed::Error { code } => {
                debug!(err = code, "dns_sd: callback error");
                vec![]
            }
        }
    }

    /// Classify `name` again; emit when the result changed.
    fn evaluate(&mut self, name: &str) -> Option<Action> {
        let inst = self.instances.get_mut(name)?;
        let txt = &inst.txt;
        let evt = classify(&self.me, &|k| txt.get(k).cloned(), inst.addrs.clone(), inst.port)?;
        if inst.last.as_ref() == Some(&evt) {
            return None;
        }
        inst.last = Some(evt.clone());
        Some(Action::Emit(evt))
    }
}

/// TXT record bytes: a run of length-prefixed `key=value` strings. The
/// first value of a repeated key wins.
pub(crate) fn parse_txt(raw: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < raw.len() {
        let n = raw[i] as usize;
        let end = (i + 1 + n).min(raw.len());
        let item = String::from_utf8_lossy(&raw[i + 1..end]);
        if let Some((k, v)) = item.split_once('=') {
            out.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
        i = end;
    }
    out
}

pub(crate) fn build_txt(pairs: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in pairs {
        let item = format!("{k}={v}");
        let bytes = &item.as_bytes()[..item.len().min(255)];
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out
}

// ---- the loop ---------------------------------------------------------------

/// Callback context: the loop's inbox plus which instance a lookup is for.
struct Ctx {
    inbox: *mut Vec<Observed>,
    name: String,
}

fn push(ctx: *mut c_void, o: Observed) {
    // SAFETY: contexts live until their ref is deallocated, and callbacks
    // only run inside DNSServiceProcessResult on the loop thread.
    unsafe {
        let ctx = &*(ctx as *const Ctx);
        (*ctx.inbox).push(o);
    }
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

extern "C" fn on_register(_: SdRef, _: Flags, err: ErrType, _: *const c_char, _: *const c_char, _: *const c_char, ctx: *mut c_void) {
    if err != 0 {
        push(ctx, Observed::Error { code: err });
    }
}

extern "C" fn on_browse(
    _: SdRef, flags: Flags, _: u32, err: ErrType, name: *const c_char, _: *const c_char, _: *const c_char,
    ctx: *mut c_void,
) {
    if err != 0 {
        return push(ctx, Observed::Error { code: err });
    }
    let name = unsafe { cstr(name) };
    push(ctx, if flags & FLAGS_ADD != 0 { Observed::BrowseAdd { name } } else { Observed::BrowseRemove { name } });
}

extern "C" fn on_resolve(
    _: SdRef, _: Flags, _: u32, err: ErrType, _: *const c_char, host: *const c_char, port_be: u16, txt_len: u16,
    txt: *const u8, ctx: *mut c_void,
) {
    if err != 0 {
        return push(ctx, Observed::Error { code: err });
    }
    let raw = if txt.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(txt, txt_len as usize) } };
    let name = unsafe { (*(ctx as *const Ctx)).name.clone() };
    push(ctx, Observed::Resolved { name, host: unsafe { cstr(host) }, port: u16::from_be(port_be), txt: parse_txt(raw) });
}

extern "C" fn on_addr(
    _: SdRef, flags: Flags, _: u32, err: ErrType, _: *const c_char, addr: *const libc::sockaddr, _: u32,
    ctx: *mut c_void,
) {
    if err != 0 {
        return push(ctx, Observed::Error { code: err });
    }
    // SAFETY: dns_sd hands a sockaddr of the family it names.
    let ip = unsafe {
        if addr.is_null() {
            None
        } else if (*addr).sa_family as i32 == libc::AF_INET {
            let sin = &*(addr as *const libc::sockaddr_in);
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))))
        } else if (*addr).sa_family as i32 == libc::AF_INET6 {
            let sin6 = &*(addr as *const libc::sockaddr_in6);
            Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
        } else {
            None
        }
    };
    if let Some(ip) = ip {
        let name = unsafe { (*(ctx as *const Ctx)).name.clone() };
        push(ctx, Observed::Addr { name, add: flags & FLAGS_ADD != 0, ip });
    }
}

/// A ref and the context its callbacks use (freed together).
struct Owned {
    sd: SdRef,
    _ctx: Box<Ctx>,
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: created by a successful DNSService* call, freed once.
        unsafe { DNSServiceRefDeallocate(self.sd) };
    }
}

#[derive(Default)]
struct Lookups {
    resolve: Option<Owned>,
    addr: Option<Owned>,
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).expect("no NUL")
}

/// Runs on the loop thread until the stop pipe is written or closed.
fn run(me: LocalIdentity, tx: mpsc::UnboundedSender<DiscoveryEvent>, stop_r: i32, ready: std::sync::mpsc::Sender<Result<(), ErrType>>) {
    let mut inbox: Box<Vec<Observed>> = Box::default();
    let inbox_ptr: *mut Vec<Observed> = &mut *inbox;
    let ctx = |name: &str| Box::new(Ctx { inbox: inbox_ptr, name: name.to_string() });
    let regtype = c(SERVICE_TYPE_DNSSD);
    let domain = c("local.");

    // Register ourselves (deallocating the ref unregisters, with a goodbye).
    let reg_ctx = ctx("");
    let txt = build_txt(&me.txt());
    let mut sd: SdRef = std::ptr::null_mut();
    let name = c(&me.device_id);
    // SAFETY: valid C strings and buffers for the duration of the call.
    let err = unsafe {
        DNSServiceRegister(
            &mut sd, 0, 0, name.as_ptr(), regtype.as_ptr(), std::ptr::null(), std::ptr::null(),
            me.listen_port.to_be(), txt.len() as u16, txt.as_ptr() as *const c_void, on_register,
            &*reg_ctx as *const Ctx as *mut c_void,
        )
    };
    let mut tracker = Tracker::new(me.clone());
    let emit_all = |tracker: &mut Tracker, o: Observed| tracker.observe(o);
    let mut base: Vec<Owned> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    if err == 0 {
        base.push(Owned { sd, _ctx: reg_ctx });
    } else if err == ERR_POLICY_DENIED {
        pending.extend(emit_all(&mut tracker, Observed::Error { code: err }));
    } else {
        let _ = ready.send(Err(err));
        return;
    }

    let browse_ctx = ctx("");
    let mut sd: SdRef = std::ptr::null_mut();
    // SAFETY: as above.
    let err = unsafe {
        DNSServiceBrowse(&mut sd, 0, 0, regtype.as_ptr(), domain.as_ptr(), on_browse, &*browse_ctx as *const Ctx as *mut c_void)
    };
    if err == 0 {
        base.push(Owned { sd, _ctx: browse_ctx });
    } else if err == ERR_POLICY_DENIED {
        pending.extend(emit_all(&mut tracker, Observed::Error { code: err }));
    } else {
        let _ = ready.send(Err(err));
        return;
    }
    let _ = ready.send(Ok(()));

    let mut lookups: HashMap<String, Lookups> = HashMap::new();
    loop {
        // Apply what the last round asked for.
        for action in pending.drain(..) {
            match action {
                Action::Emit(evt) => {
                    let _ = tx.send(evt);
                }
                Action::Forget { name } => {
                    lookups.remove(&name);
                }
                Action::Resolve { name } => {
                    let cx = ctx(&name);
                    let n = c(&name);
                    let mut sd: SdRef = std::ptr::null_mut();
                    // SAFETY: as above.
                    let err = unsafe {
                        DNSServiceResolve(&mut sd, 0, 0, n.as_ptr(), regtype.as_ptr(), domain.as_ptr(), on_resolve, &*cx as *const Ctx as *mut c_void)
                    };
                    if err == 0 {
                        lookups.entry(name).or_default().resolve = Some(Owned { sd, _ctx: cx });
                    } else {
                        debug!(err, "dns_sd: resolve failed to start");
                    }
                }
                Action::LookUp { name, host } => {
                    let cx = ctx(&name);
                    let h = c(&host);
                    let mut sd: SdRef = std::ptr::null_mut();
                    // SAFETY: as above.
                    let err = unsafe {
                        DNSServiceGetAddrInfo(&mut sd, 0, 0, PROTOCOL_IPV4_IPV6, h.as_ptr(), on_addr, &*cx as *const Ctx as *mut c_void)
                    };
                    if err == 0 {
                        // Replacing drops (deallocates) the previous lookup.
                        lookups.entry(name).or_default().addr = Some(Owned { sd, _ctx: cx });
                    } else {
                        debug!(err, "dns_sd: address lookup failed to start");
                    }
                }
            }
        }

        let refs: Vec<SdRef> = base
            .iter()
            .chain(lookups.values().flat_map(|l| l.resolve.iter().chain(l.addr.iter())))
            .map(|o| o.sd)
            .collect();
        let mut fds: Vec<libc::pollfd> = std::iter::once(stop_r)
            // SAFETY: live refs.
            .chain(refs.iter().map(|r| unsafe { DNSServiceRefSockFD(*r) }))
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        // SAFETY: fds is a valid array of fds.len() entries.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if n < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            warn!("dns_sd: poll failed; discovery stops");
            break;
        }
        if fds[0].revents != 0 {
            break; // stop requested (or the write end was closed)
        }
        for (i, fd) in fds.iter().enumerate().skip(1) {
            if fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                // SAFETY: live ref; its callbacks push into `inbox`.
                let err = unsafe { DNSServiceProcessResult(refs[i - 1]) };
                if err != 0 {
                    inbox.push(Observed::Error { code: err });
                }
            }
        }
        for o in inbox.drain(..).collect::<Vec<_>>() {
            pending.extend(tracker.observe(o));
        }
    }
    // Lookups first, then browse, then the registration (goodbye packet).
    drop(lookups);
    while let Some(o) = base.pop() {
        drop(o);
    }
}

/// The running `dns_sd` backend.
pub struct DnssdHandle {
    stop_w: i32,
    stop_r: i32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DnssdHandle {
    fn signal_stop(&self) {
        let b = [1u8];
        // SAFETY: our pipe's write end; a failed write only means it's gone.
        unsafe { libc::write(self.stop_w, b.as_ptr() as *const c_void, 1) };
    }
}

pub fn start(me: LocalIdentity) -> Result<(DnssdHandle, mpsc::UnboundedReceiver<DiscoveryEvent>), DiscoveryError> {
    let mut fds = [0i32; 2];
    // SAFETY: fds has room for two descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(DiscoveryError::DnsSd(-1));
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let stop_r = fds[0];
    let thread = std::thread::Builder::new()
        .name("localclip-dnssd".into())
        .spawn(move || run(me, tx, stop_r, ready_tx))
        .map_err(|_| DiscoveryError::DnsSd(-1))?;
    let handle = DnssdHandle { stop_w: fds[1], stop_r: fds[0], thread: Some(thread) };
    match ready_rx.recv() {
        Ok(Ok(())) => Ok((handle, rx)),
        Ok(Err(e)) => Err(DiscoveryError::DnsSd(e)), // handle drop joins nothing: the thread already returned
        Err(_) => Err(DiscoveryError::DnsSd(-1)),
    }
}

impl DiscoveryBackend for DnssdHandle {
    fn shutdown(mut self: Box<Self>, deadline: tokio::time::Instant) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
        self.signal_stop();
        let thread = self.thread.take();
        Box::pin(async move {
            let Some(t) = thread else { return Ok(()) };
            let joined = tokio::task::spawn_blocking(move || t.join());
            let res = match tokio::time::timeout_at(deadline, joined).await {
                Ok(Ok(Ok(()))) => Ok(()),
                Ok(_) => Err("dns_sd thread panicked".to_string()),
                Err(_) => Err("dns_sd thread: timed out".to_string()),
            };
            drop(self); // closes the pipe after the thread is gone
            res
        })
    }
}

impl Drop for DnssdHandle {
    /// Fallback without `shutdown`: ask the thread to stop, don't wait. The
    /// read end stays open until the thread has seen the byte (it is closed
    /// here only once the thread is known to be done).
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            self.signal_stop();
            let (r, w) = (self.stop_r, self.stop_w);
            std::thread::spawn(move || {
                let _ = t.join();
                // SAFETY: our pipe; nobody else uses it any more.
                unsafe {
                    libc::close(r);
                    libc::close(w);
                }
            });
        } else {
            // SAFETY: as above.
            unsafe {
                libc::close(self.stop_r);
                libc::close(self.stop_w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::DiscoveredPeer;
    use std::time::Duration;

    fn me() -> LocalIdentity {
        LocalIdentity {
            device_id: "me".into(),
            device_name: "Me".into(),
            platform: "ios".into(),
            group_fp: "00112233aabbccdd".into(),
            listen_port: 4000,
        }
    }

    fn peer_txt(did: &str, fp: &str, v: &str) -> HashMap<String, String> {
        [("did", did), ("name", "Mac"), ("gfp", fp), ("v", v), ("os", "macos")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const FP: &str = "00112233aabbccdd";

    /// Fake callback sequences through the tracker.
    #[test]
    fn tracker_resolves_looks_up_and_emits_once() {
        let mut t = Tracker::new(me());
        let ip: IpAddr = "192.0.2.9".parse().unwrap();
        let ip2: IpAddr = "198.51.100.9".parse().unwrap();
        assert_eq!(t.observe(Observed::BrowseAdd { name: "me".into() }), vec![], "own record");
        assert_eq!(t.observe(Observed::BrowseAdd { name: "mac".into() }), vec![Action::Resolve { name: "mac".into() }]);
        assert_eq!(t.observe(Observed::BrowseAdd { name: "mac".into() }), vec![], "second interface: one resolve");
        let resolved = Observed::Resolved { name: "mac".into(), host: "mac.local.".into(), port: 5000, txt: peer_txt("mac", FP, "2") };
        assert_eq!(t.observe(resolved.clone()), vec![Action::LookUp { name: "mac".into(), host: "mac.local.".into() }], "no address yet: no event");
        let found = |addrs: Vec<IpAddr>| {
            Action::Emit(DiscoveryEvent::Found(DiscoveredPeer {
                device_id: "mac".into(),
                device_name: "Mac".into(),
                addrs,
                port: 5000,
                platform: "macos".into(),
            }))
        };
        assert_eq!(t.observe(Observed::Addr { name: "mac".into(), add: true, ip }), vec![found(vec![ip])]);
        assert_eq!(t.observe(Observed::Addr { name: "mac".into(), add: true, ip }), vec![], "same address again");
        assert_eq!(t.observe(Observed::Addr { name: "mac".into(), add: true, ip: ip2 }), vec![found(vec![ip, ip2])]);
        assert_eq!(t.observe(resolved), vec![], "same resolve result again");
        // Gone from one of two interfaces: still there; from both: lost.
        assert_eq!(t.observe(Observed::BrowseRemove { name: "mac".into() }), vec![]);
        assert_eq!(
            t.observe(Observed::BrowseRemove { name: "mac".into() }),
            vec![Action::Forget { name: "mac".into() }, Action::Emit(DiscoveryEvent::Lost { device_id: "mac".into() })]
        );
        assert_eq!(t.observe(Observed::Addr { name: "mac".into(), add: true, ip }), vec![], "late answer for a forgotten instance");
    }

    #[test]
    fn tracker_filters_other_groups_and_reports_old_versions() {
        let mut t = Tracker::new(me());
        t.observe(Observed::BrowseAdd { name: "other".into() });
        let r = t.observe(Observed::Resolved { name: "other".into(), host: "o.local.".into(), port: 1, txt: peer_txt("other", "ffff", "2") });
        assert_eq!(r, vec![Action::LookUp { name: "other".into(), host: "o.local.".into() }]);
        assert_eq!(t.observe(Observed::Addr { name: "other".into(), add: true, ip: "192.0.2.1".parse().unwrap() }), vec![]);
        // Removed without ever being reported: no Lost.
        assert_eq!(t.observe(Observed::BrowseRemove { name: "other".into() }), vec![Action::Forget { name: "other".into() }]);

        t.observe(Observed::BrowseAdd { name: "old".into() });
        let r = t.observe(Observed::Resolved { name: "old".into(), host: "old.local.".into(), port: 1, txt: peer_txt("old", FP, "1") });
        assert!(r.contains(&Action::Emit(DiscoveryEvent::Incompatible { device_id: "old".into(), device_name: "Mac".into(), version: 1 })));
    }

    #[test]
    fn tracker_reports_policy_denied_once() {
        let mut t = Tracker::new(me());
        assert_eq!(t.observe(Observed::Error { code: ERR_POLICY_DENIED }), vec![Action::Emit(DiscoveryEvent::Denied)]);
        assert_eq!(t.observe(Observed::Error { code: ERR_POLICY_DENIED }), vec![]);
        assert_eq!(t.observe(Observed::Error { code: -65537 }), vec![]);
    }

    #[test]
    fn txt_bytes_round_trip() {
        let pairs = me().txt();
        let parsed = parse_txt(&build_txt(&pairs));
        assert_eq!(parsed.len(), pairs.len());
        for (k, v) in pairs {
            assert_eq!(parsed.get(&k), Some(&v));
        }
        assert!(parse_txt(&[3, b'a', b'=']).get("a").is_some(), "a truncated record doesn't panic");
    }

    async fn wait_found(rx: &mut mpsc::UnboundedReceiver<DiscoveryEvent>, did: &str) -> DiscoveredPeer {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(DiscoveryEvent::Found(p))) if p.device_id == did => return p,
                Ok(Some(_)) => continue,
                _ => panic!("{did} not found within 15 s"),
            }
        }
    }

    /// Two backends in one process find each other through the local
    /// mDNSResponder (no multicast needed), and a stopped one is lost.
    #[tokio::test]
    async fn two_backends_find_each_other_and_shutdown_unregisters() {
        let fp = format!("{:016x}", rand::random::<u64>());
        let id = |n: &str| LocalIdentity {
            device_id: format!("dnssd-test-{n}-{fp}"),
            device_name: n.into(),
            platform: "ios".into(),
            group_fp: fp.clone(),
            listen_port: if n == "a" { 41001 } else { 41002 },
        };
        let (a, mut rx_a) = start(id("a")).unwrap();
        let (b, mut rx_b) = start(id("b")).unwrap();
        let pb = wait_found(&mut rx_a, &id("b").device_id).await;
        assert_eq!((pb.port, pb.device_name.as_str(), pb.platform.as_str()), (41002, "b", "ios"));
        assert!(!pb.addrs.is_empty());
        let pa = wait_found(&mut rx_b, &id("a").device_id).await;
        assert_eq!(pa.port, 41001);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        Box::new(b).shutdown(deadline).await.expect("clean shutdown");
        let lost = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx_a.recv().await {
                    Some(DiscoveryEvent::Lost { device_id }) if device_id == id("b").device_id => return true,
                    Some(_) => continue,
                    None => return false,
                }
            }
        })
        .await;
        assert!(matches!(lost, Ok(true)), "a never saw b leave");
        Box::new(a).shutdown(tokio::time::Instant::now() + Duration::from_secs(3)).await.unwrap();
    }
}
