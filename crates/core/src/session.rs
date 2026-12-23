use std::fmt;

use md5::{Digest, Md5};
use uuid::Uuid;

use crate::error::CoreError;

/// Account type passed to the game as --userType.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserType {
    Msa,
    Legacy,
    Mojang,
}

impl UserType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Msa => "msa",
            Self::Legacy => "legacy",
            Self::Mojang => "mojang",
        }
    }
}

/// Identity the game needs to start. Microsoft sessions are built in phase 6.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub username: String,
    pub uuid: Uuid,
    pub access_token: String,
    pub user_type: UserType,
    pub client_id: String,
    pub xuid: String,
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Session")
            .field("username", &self.username)
            .field("uuid", &self.uuid)
            .field("access_token", &"<redacted>")
            .field("user_type", &self.user_type)
            .field("client_id", &self.client_id)
            .field("xuid", &self.xuid)
            .finish()
    }
}

impl Session {
    /// Offline profile with the UUID Minecraft derives from `OfflinePlayer:<name>`.
    pub fn offline(username: &str) -> Result<Self, CoreError> {
        if !valid_username(username) {
            return Err(CoreError::InvalidUsername(username.to_owned()));
        }
        Ok(Self {
            username: username.to_owned(),
            uuid: offline_uuid(username),
            access_token: "0".to_owned(),
            user_type: UserType::Legacy,
            client_id: String::new(),
            xuid: String::new(),
        })
    }
}

/// Java's UUID.nameUUIDFromBytes("OfflinePlayer:<name>").
pub fn offline_uuid(username: &str) -> Uuid {
    let digest = Md5::digest(format!("OfflinePlayer:{username}"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest);
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn valid_username(username: &str) -> bool {
    (3..=16).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_the_vanilla_offline_uuid() {
        assert_eq!(
            offline_uuid("Launcraft").to_string(),
            "711235fe-f00d-32c7-8619-826987e3cbed"
        );
        assert_eq!(
            offline_uuid("Launcraft").simple().to_string(),
            "711235fef00d32c78619826987e3cbed"
        );
    }

    #[test]
    fn builds_an_offline_session() {
        let session = Session::offline("Alex").expect("valid name");
        assert_eq!(session.username, "Alex");
        assert_eq!(session.access_token, "0");
        assert_eq!(session.user_type, UserType::Legacy);
        assert_eq!(session.uuid, offline_uuid("Alex"));
    }

    #[test]
    fn rejects_invalid_offline_names() {
        for bad in ["", "ab", "abcdefghijklmnopq", "bad name", "ñandu", "a-b"] {
            assert!(
                matches!(Session::offline(bad), Err(CoreError::InvalidUsername(_))),
                "{bad:?} was accepted"
            );
        }
        assert!(Session::offline("Player_123").is_ok());
    }

    #[test]
    fn debug_output_hides_the_access_token() {
        let mut session = Session::offline("Alex").expect("valid name");
        session.access_token = "super-secret-token".to_owned();
        let text = format!("{session:?}");
        assert!(!text.contains("super-secret-token"));
        assert!(text.contains("<redacted>"));
    }
}
