//! LocalClip shared core: protocol, crypto, discovery, transport, and the
//! high-level [`Node`] object that GUIs / CLIs drive.

pub mod crypto;
pub mod discovery;
pub mod embed;
pub mod latest;
pub mod node;
pub mod protocol;
pub mod sync;
pub mod transport;

pub use latest::{AppliedMeta, FetchResult, LatestCandidate, PullResult, SendReport};
pub use discovery::{Advertisement, DiscoveryMode, ExternalPeer};
pub use node::{Node, NodeConfig, NodeEvent, PeerInfo};
pub use protocol::{ClipPayload, DeviceId, Message};
