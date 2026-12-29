//! Multi-account storage for the launcher.
//!
//! `accounts.json` keeps the public profile data (names, UUIDs, skin settings
//! and which account is selected); credentials never live here: each Microsoft
//! account stores its refresh token in its own OS keyring entry.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CoreError;
use crate::paths::Paths;
use crate::session::{Session, offline_uuid};

pub const ACCOUNTS_SCHEMA: u32 = 1;
pub const ACCOUNTS_FILE: &str = "accounts.json";
pub const SKINS_DIR: &str = "skins";

/// Skin geometry model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SkinModel {
    #[default]
    Classic,
    Slim,
}

impl SkinModel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Slim => "slim",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "classic" => Some(Self::Classic),
            "slim" => Some(Self::Slim),
            _ => None,
        }
    }

    /// Spanish label shown in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Clásico",
            Self::Slim => "Delgado",
        }
    }
}

/// Where the account comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    Microsoft,
    Offline,
}

impl AccountKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Microsoft => "Microsoft",
            Self::Offline => "Sin conexión",
        }
    }
}

/// Whether the account can be used without signing in again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthState {
    #[default]
    Active,
    NeedsLogin,
}

/// One saved account. The `id` is internal and stable; `uuid` is the Minecraft
/// identity (it changes when an offline profile is renamed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub kind: AccountKind,
    pub username: String,
    pub uuid: Uuid,
    #[serde(default)]
    pub skin_model: SkinModel,
    /// Relative path (under the data directory) of the cached skin PNG.
    #[serde(default)]
    pub skin: Option<String>,
    /// Unix timestamp (seconds) of the last selection or launch.
    #[serde(default)]
    pub last_used: u64,
    #[serde(default)]
    pub auth: AuthState,
}

impl Account {
    /// Generates a random internal identifier (UUID v4 text).
    pub fn new_id() -> String {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());
            bytes = nanos.to_le_bytes();
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Uuid::from_bytes(bytes).to_string()
    }

    /// Builds an offline profile with the vanilla offline UUID.
    pub fn offline(
        name: &str,
        model: SkinModel,
        skin: Option<String>,
        last_used: u64,
    ) -> Result<Self, CoreError> {
        let _ = Session::offline(name)?;
        Ok(Self {
            id: Self::new_id(),
            kind: AccountKind::Offline,
            username: name.to_owned(),
            uuid: offline_uuid(name),
            skin_model: model,
            skin,
            last_used,
            auth: AuthState::Active,
        })
    }

    /// Builds a Microsoft account record from a completed login session.
    pub fn microsoft(id: String, session: &Session, last_used: u64) -> Self {
        Self {
            id,
            kind: AccountKind::Microsoft,
            username: session.username.clone(),
            uuid: session.uuid,
            skin_model: SkinModel::Classic,
            skin: None,
            last_used,
            auth: AuthState::Active,
        }
    }

    pub fn is_microsoft(&self) -> bool {
        self.kind == AccountKind::Microsoft
    }

    /// Offline game session for this profile.
    pub fn offline_session(&self) -> Option<Session> {
        if self.kind == AccountKind::Offline {
            Session::offline(&self.username).ok()
        } else {
            None
        }
    }

    /// Relative path used for this account's cached skin.
    pub fn skin_relative(&self) -> String {
        format!("{SKINS_DIR}/{}.png", self.id)
    }
}

/// Contents of `accounts.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AccountsFile {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub selected: Option<String>,
    #[serde(default)]
    pub accounts: Vec<Account>,
}

/// Old single-account prefs, used only while migrating.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyState {
    pub last_account: Option<String>,
    pub offline_username: Option<String>,
    pub offline_unlocked: bool,
}

impl AccountsFile {
    pub fn path(paths: &Paths) -> PathBuf {
        paths.data_dir().join(ACCOUNTS_FILE)
    }

    /// Loads `accounts.json`; missing or unreadable files are an empty store.
    pub fn load(paths: &Paths) -> Self {
        let path = Self::path(paths);
        let Ok(bytes) = fs::read(&path) else {
            return Self::default();
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut store) if store.schema <= ACCOUNTS_SCHEMA => {
                if store.schema > 0 {
                    store.schema = store.schema.min(ACCOUNTS_SCHEMA);
                }
                store
            }
            _ => Self::default(),
        }
    }

    /// Saves the store atomically (temporary file + rename).
    pub fn save(&mut self, paths: &Paths) -> Result<(), CoreError> {
        self.schema = ACCOUNTS_SCHEMA;
        let path = Self::path(paths);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| CoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|error| CoreError::Io {
            path: path.clone(),
            source: std::io::Error::other(error),
        })?;
        bytes.push(b'\n');
        let temporary = path.with_extension("json.tmp");
        {
            let mut file = fs::File::create(&temporary).map_err(|source| CoreError::Io {
                path: temporary.clone(),
                source,
            })?;
            file.write_all(&bytes).map_err(|source| CoreError::Io {
                path: temporary.clone(),
                source,
            })?;
            let _ = file.sync_all();
        }
        if fs::rename(&temporary, &path).is_err() {
            let _ = fs::remove_file(&path);
            fs::rename(&temporary, &path).map_err(|source| CoreError::Io {
                path: path.clone(),
                source,
            })?;
        }
        Ok(())
    }

    pub fn find(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|account| account.id == id)
    }

    pub fn find_by_uuid(&self, kind: AccountKind, uuid: Uuid) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|account| account.kind == kind && account.uuid == uuid)
    }

    pub fn selected_account(&self) -> Option<&Account> {
        self.selected.as_deref().and_then(|id| self.find(id))
    }

    /// Selects an existing account.
    pub fn select(&mut self, id: &str) -> bool {
        if self.find(id).is_some() {
            self.selected = Some(id.to_owned());
            true
        } else {
            false
        }
    }

    /// Marks an account as used right now (selection or launch).
    pub fn touch(&mut self, id: &str, now: u64) {
        if let Some(account) = self.find_mut(id) {
            account.last_used = now;
        }
    }

    /// Inserts or replaces an account by its internal id.
    pub fn upsert(&mut self, account: Account) -> bool {
        if let Some(existing) = self.find_mut(&account.id) {
            *existing = account;
            false
        } else {
            self.accounts.push(account);
            true
        }
    }

    /// Removes an account; if it was selected, the most recently used remaining
    /// account takes its place (or none).
    pub fn remove(&mut self, id: &str) -> Option<Account> {
        let position = self.accounts.iter().position(|account| account.id == id)?;
        let removed = self.accounts.remove(position);
        if self.selected.as_deref() == Some(id) {
            self.selected = self
                .accounts
                .iter()
                .max_by_key(|account| account.last_used)
                .map(|account| account.id.clone());
        }
        Some(removed)
    }

    /// Accounts ordered for display: most recently used first.
    pub fn by_recent(&self) -> Vec<&Account> {
        let mut ordered: Vec<&Account> = self.accounts.iter().collect();
        ordered.sort_by(|left, right| {
            right.last_used.cmp(&left.last_used).then_with(|| {
                left.username
                    .to_lowercase()
                    .cmp(&right.username.to_lowercase())
            })
        });
        ordered
    }
}

/// Migrates the previous single-account preferences into the multi-account
/// store. Returns whether the store changed. The legacy Microsoft keyring entry
/// is migrated separately once its session is restored.
pub fn migrate_legacy(store: &mut AccountsFile, legacy: &LegacyState, now: u64) -> bool {
    let mut changed = false;
    if store.schema != ACCOUNTS_SCHEMA {
        store.schema = ACCOUNTS_SCHEMA;
        changed = true;
    }
    if legacy.offline_unlocked
        && let Some(name) = legacy
            .offline_username
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        && let Ok(mut account) = Account::offline(name, SkinModel::Classic, None, now)
        && store
            .find_by_uuid(AccountKind::Offline, account.uuid)
            .is_none()
    {
        let selected_now = legacy.last_account.as_deref() == Some("offline");
        account.last_used = if selected_now {
            now
        } else {
            now.saturating_sub(1)
        };
        if selected_now {
            store.selected = Some(account.id.clone());
        }
        store.accounts.push(account);
        changed = true;
    }
    changed
}

/// Current Unix time in seconds.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Directory holding cached skins (one PNG per account id).
pub fn skins_dir(paths: &Paths) -> PathBuf {
    paths.data_dir().join(SKINS_DIR)
}

/// Cache file of an account's skin.
pub fn skin_cache_path(paths: &Paths, account_id: &str) -> PathBuf {
    skins_dir(paths).join(format!("{account_id}.png"))
}

/// Writes the cached PNG for an account and returns its relative path.
pub fn save_skin_file(paths: &Paths, account_id: &str, png: &[u8]) -> Result<String, CoreError> {
    let dir = skins_dir(paths);
    fs::create_dir_all(&dir).map_err(|source| CoreError::Io {
        path: dir.clone(),
        source,
    })?;
    let target = skin_cache_path(paths, account_id);
    fs::write(&target, png).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(format!("{SKINS_DIR}/{account_id}.png"))
}

/// Reads the cached PNG of an account, if any.
pub fn load_skin_file(paths: &Paths, account_id: &str) -> Option<Vec<u8>> {
    fs::read(skin_cache_path(paths, account_id)).ok()
}

/// Removes the cached PNG of an account (never touches game data).
pub fn remove_skin_file(paths: &Paths, account_id: &str) {
    let _ = fs::remove_file(skin_cache_path(paths, account_id));
}

/// Path helper for callers that already hold a relative `skins/...` path.
pub fn resolve_skin_path(paths: &Paths, relative: &str) -> Option<PathBuf> {
    let name = relative.strip_prefix(&format!("{SKINS_DIR}/"))?;
    let stem = name.strip_suffix(".png")?;
    if stem.is_empty() || stem.contains(['/', '\\', '.']) {
        return None;
    }
    Some(skins_dir(paths).join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> (tempfile::TempDir, Paths) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = Paths::new(temp.path().join("data"));
        (temp, paths)
    }

    #[test]
    fn migrates_the_legacy_offline_account_and_selection() {
        let mut store = AccountsFile::default();
        let legacy = LegacyState {
            last_account: Some("offline".to_owned()),
            offline_username: Some("Alex_1".to_owned()),
            offline_unlocked: true,
        };
        assert!(migrate_legacy(&mut store, &legacy, 100));
        assert_eq!(store.schema, ACCOUNTS_SCHEMA);
        assert_eq!(store.accounts.len(), 1);
        let account = &store.accounts[0];
        assert_eq!(account.kind, AccountKind::Offline);
        assert_eq!(account.username, "Alex_1");
        assert_eq!(account.uuid, offline_uuid("Alex_1"));
        assert_eq!(store.selected.as_deref(), Some(account.id.as_str()));
        // Running it again is a no-op.
        assert!(!migrate_legacy(&mut store, &legacy, 200));
        assert_eq!(store.accounts.len(), 1);
    }

    #[test]
    fn legacy_offline_is_not_migrated_without_unlock() {
        let mut store = AccountsFile::default();
        let legacy = LegacyState {
            last_account: Some("offline".to_owned()),
            offline_username: Some("Alex".to_owned()),
            offline_unlocked: false,
        };
        migrate_legacy(&mut store, &legacy, 100);
        assert_eq!(store.accounts.len(), 0);
        assert!(store.selected.is_none());
    }

    #[test]
    fn keeps_many_accounts_and_selects_the_most_recent_when_removing() {
        let (_temp, paths) = temp_paths();
        let mut store = AccountsFile::default();
        let a = Account::offline("Alex", SkinModel::Slim, None, 10).expect("a");
        let b = Account::offline("Pruebas", SkinModel::Classic, None, 30).expect("b");
        let session = Session::offline("Alex").expect("session");
        let ms = Account::microsoft(Account::new_id(), &session, 20);
        let (id_a, id_b, id_ms) = (a.id.clone(), b.id.clone(), ms.id.clone());
        assert_ne!(id_a, id_b);
        store.upsert(a);
        store.upsert(b);
        store.upsert(ms);
        assert!(store.select(&id_a));
        assert!(store.select(&id_b));
        assert_eq!(store.selected.as_deref(), Some(id_b.as_str()));
        store.save(&paths).expect("save");

        let mut loaded = AccountsFile::load(&paths);
        assert_eq!(loaded.accounts.len(), 3);
        assert_eq!(loaded.selected.as_deref(), Some(id_b.as_str()));
        assert!(loaded.find(&id_ms).is_some_and(Account::is_microsoft));
        assert_eq!(
            loaded.find(&id_a).map(|a| a.skin_model),
            Some(SkinModel::Slim)
        );

        let removed = loaded.remove(&id_b).expect("removed selected");
        assert_eq!(removed.username, "Pruebas");
        assert_eq!(loaded.selected.as_deref(), Some(id_ms.as_str()));
        loaded.remove(&id_ms);
        assert_eq!(loaded.selected.as_deref(), Some(id_a.as_str()));
        loaded.remove(&id_a);
        assert!(loaded.selected.is_none());
        assert_eq!(loaded.accounts.len(), 0);
    }

    #[test]
    fn finds_accounts_by_minecraft_uuid() {
        let mut store = AccountsFile::default();
        let session = Session::offline("Alex").expect("session");
        let ms = Account::microsoft(Account::new_id(), &session, 1);
        let uuid = ms.uuid;
        store.upsert(ms);
        assert!(store.find_by_uuid(AccountKind::Microsoft, uuid).is_some());
        assert!(store.find_by_uuid(AccountKind::Offline, uuid).is_none());
    }

    #[test]
    fn caches_skins_per_account_id() {
        let (_temp, paths) = temp_paths();
        let id = Account::new_id();
        let relative = save_skin_file(&paths, &id, b"png-bytes").expect("save skin");
        assert_eq!(relative, format!("skins/{id}.png"));
        assert_eq!(
            load_skin_file(&paths, &id).as_deref(),
            Some(&b"png-bytes"[..])
        );
        assert!(resolve_skin_path(&paths, &relative).is_some());
        assert!(resolve_skin_path(&paths, "skins/../escape.png").is_none());
        remove_skin_file(&paths, &id);
        assert!(load_skin_file(&paths, &id).is_none());
    }
}
