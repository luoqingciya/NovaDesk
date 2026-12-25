use novadesk_domain::{DeviceId, SessionScope};
use novadesk_transport::{DeviceKeypair, PeerIdentityStore};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_SIGNAL_URL: &str = "ws://127.0.0.1:18081/ws/v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDevice {
    pub id: String,
    pub alias: String,
    pub last_connected_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQuality {
    Smooth,
    #[default]
    Balanced,
    Sharp,
    LowLatency,
}

impl VideoQuality {
    pub fn params(self) -> (u32, u8, u64) {
        // (max_width, jpeg_quality, target_fps)
        match self {
            Self::Smooth => (960, 52, 30),
            Self::Balanced => (1280, 68, 35),
            Self::Sharp => (1920, 80, 30),
            Self::LowLatency => (1280, 60, 60),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unattended {
    pub enabled: bool,
    pub allow_control: bool,
    pub trusted: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedConfig {
    pub device_id: String,
    pub keypair_seed_hex: String,
    pub signal_url: String,
    pub pinned_peers: HashMap<String, String>,
    pub saved_devices: Vec<SavedDevice>,
    pub recent_devices: Vec<SavedDevice>,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub locale: String,
    pub video_quality: VideoQuality,
    pub one_time_password_enabled: bool,
    pub permanent_password_key_hex: Option<String>,
    pub unattended: Unattended,
    pub require_password: bool,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        let kp = DeviceKeypair::generate();
        Self {
            device_id: generate_numeric_device_id(),
            keypair_seed_hex: encode_hex(&kp.seed_bytes()),
            signal_url: DEFAULT_SIGNAL_URL.to_string(),
            pinned_peers: HashMap::new(),
            saved_devices: Vec::new(),
            recent_devices: Vec::new(),
            close_to_tray: cfg!(not(target_os = "android")),
            start_minimized: false,
            locale: "zh-CN".to_string(),
            video_quality: VideoQuality::Balanced,
            one_time_password_enabled: cfg!(not(target_os = "android")),
            permanent_password_key_hex: None,
            unattended: Unattended::default(),
            require_password: false,
        }
    }
}

impl PersistedConfig {
    pub fn load_or_create(path: PathBuf) -> (Self, Option<PathBuf>) {
        if path.exists() {
            match std::fs::read_to_string(&path) {
                Ok(raw) => {
                    if let Ok(mut cfg) = serde_json::from_str::<PersistedConfig>(&raw) {
                        if DeviceId::new(&cfg.device_id).is_err() {
                            cfg.device_id = generate_numeric_device_id();
                        }
                        if decode_seed(&cfg.keypair_seed_hex).is_none() {
                            cfg.keypair_seed_hex =
                                encode_hex(&DeviceKeypair::generate().seed_bytes());
                        }
                        if cfg.signal_url.trim().is_empty() {
                            cfg.signal_url = DEFAULT_SIGNAL_URL.to_string();
                        }
                        if cfg!(target_os = "android") {
                            cfg.close_to_tray = false;
                            cfg.start_minimized = false;
                            cfg.one_time_password_enabled = false;
                        }
                        let _ = save_atomic(&path, &cfg);
                        return (cfg, Some(path));
                    }
                    // Preserve corrupt config file before regenerating a fresh identity.
                    let backup = path.with_extension("json.corrupt");
                    let _ = std::fs::rename(&path, &backup);
                }
                Err(_) => {
                    let backup = path.with_extension("json.unreadable");
                    let _ = std::fs::rename(&path, &backup);
                }
            }
        }
        let cfg = Self::default();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = save_atomic(&path, &cfg);
        (cfg, Some(path))
    }

    pub fn save_to(&self, path: Option<&Path>) -> Result<(), String> {
        let Some(p) = path else {
            return Ok(());
        };
        save_atomic(p, self)
    }

    pub fn keypair(&self) -> DeviceKeypair {
        if let Some(seed) = decode_seed(&self.keypair_seed_hex) {
            DeviceKeypair::from_seed(seed)
        } else {
            DeviceKeypair::generate()
        }
    }

    pub fn identity_store(&self) -> PeerIdentityStore {
        let mut map = HashMap::new();
        for (peer_id, hex_pk) in &self.pinned_peers {
            if let Some(bytes) = decode_hex(hex_pk) {
                if bytes.len() == 32 {
                    map.insert(peer_id.clone(), bytes);
                }
            }
        }
        PeerIdentityStore::from_entries(map)
    }

    pub fn absorb_identity_store(&mut self, store: &PeerIdentityStore) -> bool {
        let mut changed = false;
        for (peer_id, pk_bytes) in store.entries() {
            let hex_pk = encode_hex(pk_bytes);
            if self.pinned_peers.get(peer_id) != Some(&hex_pk) {
                self.pinned_peers.insert(peer_id.clone(), hex_pk);
                changed = true;
            }
        }
        changed
    }

    pub fn upsert_saved_device(
        &mut self,
        id: &str,
        alias: Option<&str>,
        last_connected_ms: Option<u64>,
    ) {
        if let Some(existing) = self.saved_devices.iter_mut().find(|d| d.id == id) {
            if let Some(a) = alias {
                if !a.trim().is_empty() {
                    existing.alias = a.trim().to_string();
                }
            }
            if last_connected_ms.is_some() {
                existing.last_connected_ms = last_connected_ms;
            }
        } else {
            let clean_alias = alias
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_string();
            self.saved_devices.insert(
                0,
                SavedDevice {
                    id: id.to_string(),
                    alias: clean_alias,
                    last_connected_ms,
                },
            );
        }
        self.saved_devices.truncate(32);
    }

    pub fn record_connection(&mut self, id: &str, now_ms: u64) {
        if let Some(saved) = self.saved_devices.iter_mut().find(|d| d.id == id) {
            saved.last_connected_ms = Some(now_ms);
        }
        self.recent_devices.retain(|d| d.id != id);
        self.recent_devices.insert(
            0,
            SavedDevice {
                id: id.to_string(),
                alias: id.to_string(),
                last_connected_ms: Some(now_ms),
            },
        );
        self.recent_devices.truncate(32);
    }

    pub fn trusted_caller(&self, id: &str, key: &[u8]) -> bool {
        self.unattended.enabled
            && !self.require_password
            && key.len() == 32
            && self.unattended.trusted.get(id).is_some_and(|pin| {
                self.pinned_peers.get(id) == Some(pin) && *pin == encode_hex(key)
            })
    }

    pub fn automatic_scope(&self, requested: SessionScope) -> Option<SessionScope> {
        self.unattended
            .enabled
            .then_some(if self.unattended.allow_control {
                requested
            } else {
                SessionScope::ViewOnly
            })
    }

    pub fn permanent_password_key(&self) -> Option<[u8; 32]> {
        let raw = self.permanent_password_key_hex.as_deref()?;
        decode_seed(raw)
    }

    pub fn remove_saved_device(&mut self, id: &str) {
        self.saved_devices.retain(|d| d.id != id);
    }
}

fn save_atomic(path: &Path, cfg: &PersistedConfig) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let suffix = OsRng.next_u64();
    let tmp = path.with_extension(format!("json.{suffix:016x}.tmp"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp).map_err(|e| e.to_string())?;
    if let Err(err) = file.write_all(format!("{json}\n").as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    let _ = file.sync_all();
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

pub fn generate_numeric_device_id() -> String {
    let raw = OsRng.next_u32();
    let num = 100_000_000u32 + (raw % 900_000_000u32);
    format!("{num}")
}

pub fn normalize_device_id_input(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(raw: &str) -> Option<Vec<u8>> {
    let s = raw.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let (pairs, _) = s.as_bytes().as_chunks::<2>();
    for pair in pairs {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn decode_seed(raw: &str) -> Option<[u8; 32]> {
    let bytes = decode_hex(raw)?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_never_enables_automatic_access() {
        let cfg: PersistedConfig = serde_json::from_str(r#"{"require_password":true}"#).unwrap();
        assert!(cfg.require_password);
        assert!(!cfg.start_minimized);
        assert_eq!(cfg.unattended, Unattended::default());
    }

    #[test]
    fn start_minimized_defaults_false_and_persists() {
        let dir =
            std::env::temp_dir().join(format!("novadesk-min-{}", generate_numeric_device_id()));
        let cfg_path = dir.join("config.json");
        let (mut cfg, path_opt) = PersistedConfig::load_or_create(cfg_path.clone());
        assert!(!cfg.start_minimized);
        cfg.start_minimized = true;
        cfg.save_to(path_opt.as_deref()).unwrap();

        let (reloaded, _) = PersistedConfig::load_or_create(cfg_path);
        assert!(reloaded.start_minimized);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_persists_device_id_keys_and_saved_devices() {
        let dir =
            std::env::temp_dir().join(format!("novadesk-cfg-{}", generate_numeric_device_id()));
        let cfg_path = dir.join("config.json");
        let (mut cfg, path_opt) = PersistedConfig::load_or_create(cfg_path.clone());
        assert_eq!(cfg.device_id.len(), 9);
        assert!(DeviceId::new(&cfg.device_id).is_ok());
        assert_eq!(cfg.signal_url, DEFAULT_SIGNAL_URL);

        let orig_fp = cfg.keypair().fingerprint();
        cfg.upsert_saved_device("987654321", Some("Lab PC"), Some(12345));
        cfg.save_to(path_opt.as_deref()).unwrap();

        let (reloaded, _) = PersistedConfig::load_or_create(cfg_path);
        assert_eq!(reloaded.device_id, cfg.device_id);
        assert_eq!(reloaded.keypair().fingerprint(), orig_fp);
        assert_eq!(reloaded.saved_devices.len(), 1);
        assert_eq!(reloaded.saved_devices[0].alias, "Lab PC");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_connections_are_distinct_from_favorites() {
        let mut cfg = PersistedConfig::default();
        cfg.upsert_saved_device("lab1", Some("Office"), None);
        cfg.record_connection("lab1", 1);
        cfg.record_connection("lab2", 2);
        cfg.record_connection("lab1", 3);
        assert_eq!(cfg.recent_devices.len(), 2);
        assert_eq!(cfg.recent_devices[0].id, "lab1");
        assert_eq!(cfg.saved_devices.len(), 1);
        assert_eq!(cfg.saved_devices[0].alias, "Office");
        assert_eq!(cfg.saved_devices[0].last_connected_ms, Some(3));
        cfg.remove_saved_device("lab1");
        assert_eq!(cfg.recent_devices.len(), 2);
    }

    #[test]
    fn permanent_password_stores_only_derived_key_hex() {
        let dir =
            std::env::temp_dir().join(format!("novadesk-pw-{}", generate_numeric_device_id()));
        let cfg_path = dir.join("config.json");
        let (mut cfg, path_opt) = PersistedConfig::load_or_create(cfg_path.clone());
        let key = novadesk_transport::derive_password_key("MyLongTermPass88");
        cfg.permanent_password_key_hex = Some(encode_hex(&key));
        cfg.require_password = true;
        cfg.save_to(path_opt.as_deref()).unwrap();

        let disk_text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(!disk_text.contains("MyLongTermPass88"));
        let (reloaded, _) = PersistedConfig::load_or_create(cfg_path);
        assert!(reloaded.require_password);
        assert_eq!(reloaded.permanent_password_key(), Some(key));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
