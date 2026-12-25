//! SQLite-backed user accounts with Argon2id password hashing.

use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{Error as PasswordHashError, SaltString},
};
use om_common::validation::{normalize_username, validate_password};
use rand_core::OsRng;
use rusqlite::{Connection, Error as SqliteError, OptionalExtension, params};
use uuid::Uuid;

const DUMMY_PASSWORD: &str = "offline-messenger-dummy-password";

/// Public account data. Password hashes are intentionally kept private.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub user_id: Uuid,
    pub username: String,
    pub created_at: i64,
}

/// Account operation failure without credential or database details.
#[derive(Debug)]
pub enum AccountError {
    InvalidUsername,
    InvalidPassword,
    UsernameTaken,
    Storage(SqliteError),
    PasswordHash,
    Clock,
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUsername => formatter.write_str("invalid username"),
            Self::InvalidPassword => formatter.write_str("invalid password"),
            Self::UsernameTaken => formatter.write_str("username is already registered"),
            Self::Storage(_) => formatter.write_str("account storage failed"),
            Self::PasswordHash => formatter.write_str("password hashing failed"),
            Self::Clock => formatter.write_str("system clock is unavailable"),
        }
    }
}

impl std::error::Error for AccountError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage(error) => Some(error),
            _ => None,
        }
    }
}

/// Stores user accounts in SQLite and verifies credentials.
pub struct AccountStore {
    connection: Connection,
    dummy_password_hash: String,
}

impl AccountStore {
    /// Opens a file-backed account database and creates its schema if needed.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, AccountError> {
        let connection = Connection::open(path).map_err(AccountError::Storage)?;
        Self::from_connection(connection)
    }

    /// Creates an isolated in-memory account database.
    pub fn in_memory() -> Result<Self, AccountError> {
        let connection = Connection::open_in_memory().map_err(AccountError::Storage)?;
        Self::from_connection(connection)
    }

    fn from_connection(connection: Connection) -> Result<Self, AccountError> {
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS users (
                    user_id TEXT PRIMARY KEY NOT NULL,
                    username TEXT NOT NULL COLLATE BINARY UNIQUE,
                    password_hash TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                );",
            )
            .map_err(AccountError::Storage)?;

        let dummy_password_hash = hash_password(DUMMY_PASSWORD)?;
        Ok(Self {
            connection,
            dummy_password_hash,
        })
    }

    /// Creates an account after validating inputs and hashing its password.
    pub fn create_user(&self, username: &str, password: &str) -> Result<User, AccountError> {
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AccountError::Clock)?
            .as_secs();
        let created_at = i64::try_from(created_at).map_err(|_| AccountError::Clock)?;
        self.create_user_at(username, password, created_at)
    }

    pub(crate) fn create_user_at(
        &self,
        username: &str,
        password: &str,
        created_at: i64,
    ) -> Result<User, AccountError> {
        let username = normalize_username(username).map_err(|_| AccountError::InvalidUsername)?;
        validate_password(password).map_err(|_| AccountError::InvalidPassword)?;
        let password_hash = hash_password(password)?;
        let user_id = Uuid::new_v4();

        let result = self.connection.execute(
            "INSERT INTO users (user_id, username, password_hash, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![user_id.to_string(), username, password_hash, created_at],
        );

        if let Err(error) = result {
            if matches!(
                &error,
                SqliteError::SqliteFailure(code, _)
                    if code.code == rusqlite::ErrorCode::ConstraintViolation
            ) && self.find_user_by_username(&username)?.is_some()
            {
                return Err(AccountError::UsernameTaken);
            }
            return Err(AccountError::Storage(error));
        }

        Ok(User {
            user_id,
            username,
            created_at,
        })
    }

    /// Finds public account data by a case-insensitive username.
    pub fn find_user_by_username(&self, username: &str) -> Result<Option<User>, AccountError> {
        let username = match normalize_username(username) {
            Ok(username) => username,
            Err(_) => return Ok(None),
        };

        let row = self
            .connection
            .query_row(
                "SELECT user_id, username, created_at FROM users WHERE username = ?1",
                [username],
                |row| {
                    let user_id: String = row.get(0)?;
                    let created_at: i64 = row.get(2)?;
                    Ok((user_id, row.get::<_, String>(1)?, created_at))
                },
            )
            .optional()
            .map_err(AccountError::Storage)?;

        row.map(|(user_id, username, created_at)| {
            Uuid::parse_str(&user_id)
                .map(|user_id| User {
                    user_id,
                    username,
                    created_at,
                })
                .map_err(|_| AccountError::Storage(SqliteError::InvalidQuery))
        })
        .transpose()
    }

    /// Returns false for both an unknown username and an incorrect password.
    pub fn verify_password(&self, username: &str, password: &str) -> Result<bool, AccountError> {
        let normalized_username = match normalize_username(username) {
            Ok(username) => username,
            Err(_) => return Ok(false),
        };
        if validate_password(password).is_err() {
            return Ok(false);
        }

        let password_hash = self
            .connection
            .query_row(
                "SELECT password_hash FROM users WHERE username = ?1",
                [normalized_username],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(AccountError::Storage)?
            .unwrap_or_else(|| self.dummy_password_hash.clone());

        let parsed_hash =
            PasswordHash::new(&password_hash).map_err(|_| AccountError::PasswordHash)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok()
            && password_hash != self.dummy_password_hash)
    }
}

fn hash_password(password: &str) -> Result<String, AccountError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_: PasswordHashError| AccountError::PasswordHash)
}

#[cfg(test)]
mod tests {
    use super::{AccountError, AccountStore};

    const PASSWORD: &str = "correct horse battery";

    #[test]
    fn creates_normalized_accounts_with_distinct_uuid_v4_ids() {
        let store = AccountStore::in_memory().expect("in-memory database should open");
        let first = store
            .create_user_at("Alice_7", PASSWORD, 1_700_000_000)
            .expect("valid account should be created");
        let second = store
            .create_user_at("Bob_8", PASSWORD, 1_700_000_001)
            .expect("valid account should be created");

        assert_eq!(first.username, "alice_7");
        assert_eq!(first.created_at, 1_700_000_000);
        assert_eq!(first.user_id.get_version_num(), 4);
        assert_ne!(first.user_id, second.user_id);
        assert_eq!(store.find_user_by_username("ALICE_7").unwrap(), Some(first));
    }

    #[test]
    fn rejects_duplicate_usernames_without_inserting_another_row() {
        let store = AccountStore::in_memory().expect("in-memory database should open");
        store
            .create_user_at("Alice", PASSWORD, 1_700_000_000)
            .expect("first account should be created");

        assert!(matches!(
            store.create_user_at("ALICE", PASSWORD, 1_700_000_001),
            Err(AccountError::UsernameTaken)
        ));
        let count: i64 = store
            .connection
            .query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn stores_only_an_argon2id_hash_and_verifies_credentials() {
        let store = AccountStore::in_memory().expect("in-memory database should open");
        store
            .create_user_at("alice", PASSWORD, 1_700_000_000)
            .expect("account should be created");
        let password_hash: String = store
            .connection
            .query_row("SELECT password_hash FROM users", [], |row| row.get(0))
            .unwrap();

        assert!(password_hash.starts_with("$argon2id$"));
        assert_ne!(password_hash, PASSWORD);
        assert!(store.verify_password("ALICE", PASSWORD).unwrap());
        assert!(
            !store
                .verify_password("alice", "incorrect password")
                .unwrap()
        );
        assert!(!store.verify_password("missing", PASSWORD).unwrap());
    }

    #[test]
    fn rejects_oversized_password_before_inserting_an_account() {
        let store = AccountStore::in_memory().expect("in-memory database should open");
        let oversized_password = "💥".repeat(129);

        assert!(matches!(
            store.create_user_at("alice", &oversized_password, 1_700_000_000),
            Err(AccountError::InvalidPassword)
        ));
        let count: i64 = store
            .connection
            .query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}
