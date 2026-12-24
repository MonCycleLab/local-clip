//! `state.json` in the app config dir (plan §5.4, D7).
//!
//! Holds no group code and nothing derived from it (D31): only whether
//! there is a group and a random `group_id` unrelated to the code. The code
//! (with the same `group_id`) lives in [`crate::secret`]. Every write goes to a temp file first and is
//! then renamed over the old one, so a crash never leaves half a file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blocked {
    /// Group the ids were blocked in; a list from another group is void.
    pub group_id: String,
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub schema: u32,
    pub device_id: String,
    pub device_name: String,
    pub has_group: bool,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub autostart: bool,
    /// Random per created/joined group (OsRng), unrelated to the code (D31).
    #[serde(default)]
    pub group_id: String,
    pub blocked: Blocked,
}

impl State {
    pub fn fresh() -> Self {
        State {
            schema: SCHEMA,
            device_id: random_device_id(),
            device_name: default_device_name(),
            has_group: false,
            port: 0,
            paused: false,
            autostart: false,
            group_id: String::new(),
            blocked: Blocked { group_id: String::new(), ids: Vec::new() },
        }
    }

    /// Blocked ids that apply to the current group (§5.4).
    pub fn blocked_ids(&self) -> Vec<String> {
        if self.has_group && self.blocked.group_id == self.group_id {
            self.blocked.ids.clone()
        } else {
            Vec::new()
        }
    }
}

/// Writes `bytes` to `path` atomically (temp file + rename).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

type Writer = dyn Fn(&Path, &[u8]) -> std::io::Result<()> + Send + Sync;

pub struct Store {
    path: PathBuf,
    state: Mutex<State>,
    /// Replaceable for the §5.7 fault-injection tests.
    writer: Arc<Writer>,
}

impl Store {
    /// Loads `dir/state.json`, or starts fresh (and saves) when it is missing
    /// or unreadable. A pre-0.4.0 file (other schema) is not migrated (D2).
    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("state.json");
        let loaded = match std::fs::read(&path) {
            Ok(raw) => match serde_json::from_slice::<State>(&raw) {
                Ok(s) if s.schema == SCHEMA => Some(s),
                Ok(s) => {
                    tracing::warn!(schema = s.schema, "state.json has another schema; starting fresh");
                    None
                }
                Err(e) => {
                    tracing::warn!(error = %e, "state.json unreadable; starting fresh");
                    None
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let fresh = loaded.is_none();
        let store = Store {
            path,
            state: Mutex::new(loaded.unwrap_or_else(State::fresh)),
            writer: Arc::new(write_atomic),
        };
        if fresh {
            store.save()?;
        }
        Ok(store)
    }

    pub fn get(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    /// Apply `f` to a copy, write it, and only then make it current. On a
    /// write error nothing changes, in memory or on disk.
    pub fn update(&self, f: impl FnOnce(&mut State)) -> anyhow::Result<State> {
        let mut guard = self.state.lock().unwrap();
        let mut next = guard.clone();
        f(&mut next);
        let raw = serde_json::to_vec_pretty(&next)?;
        (self.writer)(&self.path, &raw)?;
        *guard = next.clone();
        Ok(next)
    }

    fn save(&self) -> anyhow::Result<()> {
        self.update(|_| ()).map(|_| ())
    }

    #[cfg(test)]
    pub fn set_writer(&mut self, w: Arc<Writer>) {
        self.writer = w;
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// 12 hex characters from the OS RNG (plan §5.4).
fn random_device_id() -> String {
    random_hex(6)
}

/// 16 hex characters from the OS RNG (D31).
pub fn random_group_id() -> String {
    random_hex(8)
}

fn random_hex(n: usize) -> String {
    use rand::RngCore;
    let mut b = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn default_device_name() -> String {
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .map(|h| h.trim_end_matches(".local").to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "This computer".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "lc-store-{tag}-{}-{}",
            std::process::id(),
            random_device_id()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn fresh_state_is_saved_and_reloaded() {
        let dir = temp_dir("fresh");
        let s = Store::load(&dir).unwrap();
        let st = s.get();
        assert_eq!(st.schema, SCHEMA);
        assert_eq!(st.device_id.len(), 12);
        assert!(st.device_id.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!st.has_group);
        assert_eq!(Store::load(&dir).unwrap().get(), st);
        assert!(!dir.join("state.tmp").exists());
    }

    #[test]
    fn failed_write_changes_nothing() {
        let dir = temp_dir("failw");
        let mut s = Store::load(&dir).unwrap();
        let before = std::fs::read(s.path()).unwrap();
        s.set_writer(Arc::new(|_: &Path, _: &[u8]| Err(std::io::Error::other("injected"))));
        assert!(s.update(|st| st.has_group = true).is_err());
        assert!(!s.get().has_group);
        assert_eq!(std::fs::read(s.path()).unwrap(), before);
    }

    #[test]
    fn other_schema_or_garbage_starts_fresh() {
        let dir = temp_dir("schema");
        std::fs::write(dir.join("state.json"), br#"{"device_id":"x","device_name":"y","group_code":"123456","port":1,"blocked":[]}"#).unwrap();
        let st = Store::load(&dir).unwrap().get();
        assert!(!st.has_group);
        let raw = std::fs::read_to_string(dir.join("state.json")).unwrap();
        assert!(!raw.contains("group_code") && !raw.contains("123456"));
        std::fs::write(dir.join("state.json"), b"not json").unwrap();
        assert!(!Store::load(&dir).unwrap().get().has_group);
    }

    #[test]
    fn blocklist_of_another_group_is_void() {
        let mut st = State::fresh();
        st.has_group = true;
        st.group_id = "aaaa".into();
        st.blocked = Blocked { group_id: "bbbb".into(), ids: vec!["x".into()] };
        assert!(st.blocked_ids().is_empty());
        st.blocked.group_id = "aaaa".into();
        assert_eq!(st.blocked_ids(), vec!["x".to_string()]);
    }
}
