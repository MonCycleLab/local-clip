//! `mdns-sd` backend (every platform but iOS). Moved unchanged from the
//! former `discovery.rs`; TXT handling goes through [`super::classify`].

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use tokio::sync::mpsc;

use super::{classify, DiscoveryBackend, DiscoveryError, DiscoveryEvent, LocalIdentity, SERVICE_TYPE};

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
pub fn start(me: &LocalIdentity) -> Result<(DiscoveryHandle, mpsc::UnboundedReceiver<DiscoveryEvent>), DiscoveryError> {
    let daemon = ServiceDaemon::new()?;
    // Don't leave a half-started daemon thread behind if a later step fails.
    let fail = |daemon: &ServiceDaemon, e: mdns_sd::Error| {
        let _ = daemon.shutdown();
        DiscoveryError::Mdns(e)
    };
    // Register ourselves.
    let instance_name = me.device_id.clone();
    let hostname = format!("{}.local.", me.device_id);
    let props: HashMap<String, String> = me.txt().into_iter().collect();
    let listen_port = me.listen_port;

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
    let me = me.clone();

    let browse_thread = std::thread::spawn(move || {
        while let Ok(evt) = browser.recv() {
            match evt {
                ServiceEvent::ServiceResolved(info) => {
                    let props = info.get_properties();
                    let txt = |k: &str| props.iter().find(|p| p.key() == k).map(|p| p.val_str().to_string());
                    let addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                    if let Some(evt) = classify(&me, &txt, addrs, info.get_port()) {
                        let _ = tx.send(evt);
                    }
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

impl DiscoveryBackend for DiscoveryHandle {
    fn verify(&self, device_id: &str) {
        DiscoveryHandle::verify(self, device_id)
    }

    fn shutdown(self: Box<Self>, deadline: tokio::time::Instant) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
        Box::pin(DiscoveryHandle::shutdown(*self, deadline))
    }
}
