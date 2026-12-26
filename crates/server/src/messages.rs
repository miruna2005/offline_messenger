//! Durable message persistence and idempotent acknowledgements.

use std::path::Path;

use om_common::protocol::Message;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

/// A durable message creation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendMessageResult {
    /// Full message sent to the recipient.
    pub message: Message,
    /// State at the original acceptance time.
    pub delivery_state: DeliveryState,
}

/// Message delivery state persisted by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryState {
    /// Persisted and awaiting recipient confirmation.
    Pending,
    /// Recipient confirmation has been stored.
    Delivered,
}

impl DeliveryState {
    /// Returns the stable protocol value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
        }
    }
}

/// Errors returned by the message store.
#[derive(Debug, thiserror::Error)]
pub enum MessageStoreError {
    /// SQLite operation failed.
    #[error("message storage operation failed")]
    Storage(#[from] rusqlite::Error),
    /// An idempotency key was reused with a different payload.
    #[error("client message id was reused with different data")]
    RequestIdConflict,
    /// Message does not exist.
    #[error("message does not exist")]
    NotFound,
    /// Message belongs to another recipient.
    #[error("message belongs to another recipient")]
    NotAllowed,
    /// Persisted identifier was malformed.
    #[error("message storage contains an invalid identifier")]
    CorruptIdentifier,
}

/// SQLite store for messages and sender-scoped idempotency keys.
pub struct MessageStore {
    connection: Connection,
}

impl MessageStore {
    /// Opens a file-backed message store and creates its tables if necessary.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MessageStoreError> {
        Self::from_connection(Connection::open(path)?)
    }

    /// Creates an isolated in-memory message store.
    pub fn in_memory() -> Result<Self, MessageStoreError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, MessageStoreError> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS messages (
                message_id TEXT PRIMARY KEY NOT NULL,
                sender_id TEXT NOT NULL,
                recipient_id TEXT NOT NULL,
                body TEXT NOT NULL,
                sent_at TEXT NOT NULL,
                reply_to TEXT,
                delivery_state TEXT NOT NULL CHECK (delivery_state IN ('pending', 'delivered'))
            );
            CREATE INDEX IF NOT EXISTS messages_recipient_pending
                ON messages (recipient_id, delivery_state, sent_at, message_id);
            CREATE TABLE IF NOT EXISTS client_message_requests (
                sender_id TEXT NOT NULL,
                client_message_id TEXT NOT NULL,
                recipient_id TEXT NOT NULL,
                body TEXT NOT NULL,
                reply_to TEXT,
                message_id TEXT NOT NULL UNIQUE,
                PRIMARY KEY (sender_id, client_message_id)
            );",
        )?;
        Ok(Self { connection })
    }

    /// Atomically persists a message and its idempotency key.
    pub fn send_message(
        &mut self,
        sender_id: Uuid,
        recipient_id: Uuid,
        client_message_id: Uuid,
        body: &str,
        sent_at: &str,
        reply_to: Option<Uuid>,
    ) -> Result<SendMessageResult, MessageStoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = transaction
            .query_row(
                "SELECT request.recipient_id, request.body, request.reply_to,
                        message.message_id, message.sent_at, message.delivery_state
                 FROM client_message_requests AS request
                 JOIN messages AS message ON message.message_id = request.message_id
                 WHERE request.sender_id = ?1 AND request.client_message_id = ?2",
                params![sender_id.to_string(), client_message_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;

        if let Some((
            existing_recipient,
            existing_body,
            existing_reply,
            message_id,
            sent_at,
            state,
        )) = existing
        {
            let expected_reply = reply_to.map(|id| id.to_string());
            if existing_recipient != recipient_id.to_string()
                || existing_body != body
                || existing_reply != expected_reply
            {
                return Err(MessageStoreError::RequestIdConflict);
            }
            let message = load_message(&transaction, &message_id)?;
            // The contract returns the acceptance-time state on retry, which is
            // always `pending`; the persisted `state` column is ignored here.
            if !matches!(state.as_str(), "pending" | "delivered") {
                return Err(MessageStoreError::CorruptIdentifier);
            }
            return Ok(SendMessageResult {
                message: Message { sent_at, ..message },
                delivery_state: DeliveryState::Pending,
            });
        }

        let message = Message {
            message_id: Uuid::new_v4(),
            sender_id,
            recipient_id,
            body: body.to_owned(),
            sent_at: sent_at.to_owned(),
            reply_to,
        };
        transaction.execute(
            "INSERT INTO messages
                (message_id, sender_id, recipient_id, body, sent_at, reply_to, delivery_state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending')",
            params![
                message.message_id.to_string(),
                sender_id.to_string(),
                recipient_id.to_string(),
                body,
                sent_at,
                reply_to.map(|id| id.to_string())
            ],
        )?;
        transaction.execute(
            "INSERT INTO client_message_requests
                (sender_id, client_message_id, recipient_id, body, reply_to, message_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                sender_id.to_string(),
                client_message_id.to_string(),
                recipient_id.to_string(),
                body,
                reply_to.map(|id| id.to_string()),
                message.message_id.to_string()
            ],
        )?;
        transaction.commit()?;
        Ok(SendMessageResult {
            message,
            delivery_state: DeliveryState::Pending,
        })
    }

    /// Marks a recipient-owned message delivered; repeated ACKs are successful.
    pub fn acknowledge(
        &mut self,
        recipient_id: Uuid,
        message_id: Uuid,
    ) -> Result<(), MessageStoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owner = transaction
            .query_row(
                "SELECT recipient_id FROM messages WHERE message_id = ?1",
                [message_id.to_string()],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(owner) = owner else {
            return Err(MessageStoreError::NotFound);
        };
        if owner != recipient_id.to_string() {
            return Err(MessageStoreError::NotAllowed);
        }
        transaction.execute(
            "UPDATE messages SET delivery_state = 'delivered'
             WHERE message_id = ?1 AND recipient_id = ?2 AND delivery_state = 'pending'",
            params![message_id.to_string(), recipient_id.to_string()],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

fn load_message(connection: &Connection, message_id: &str) -> Result<Message, MessageStoreError> {
    let row = connection.query_row(
        "SELECT message_id, sender_id, recipient_id, body, sent_at, reply_to
         FROM messages WHERE message_id = ?1",
        [message_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        },
    )?;
    let parse_id =
        |value: String| Uuid::parse_str(&value).map_err(|_| MessageStoreError::CorruptIdentifier);
    Ok(Message {
        message_id: parse_id(row.0)?,
        sender_id: parse_id(row.1)?,
        recipient_id: parse_id(row.2)?,
        body: row.3,
        sent_at: row.4,
        reply_to: row.5.map(parse_id).transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::{DeliveryState, MessageStore, MessageStoreError};
    use uuid::Uuid;

    #[test]
    fn message_and_idempotency_key_are_persisted_once() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let sender = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        let first = store
            .send_message(
                sender,
                recipient,
                client_id,
                "hello",
                "2026-01-02T03:04:05Z",
                None,
            )
            .expect("message should persist");
        let retry = store
            .send_message(
                sender,
                recipient,
                client_id,
                "hello",
                "2026-01-02T03:04:06Z",
                None,
            )
            .expect("identical retry should succeed");

        assert_eq!(first, retry);
        assert_eq!(first.delivery_state, DeliveryState::Pending);
        assert_eq!(first.message.sent_at, "2026-01-02T03:04:05Z");
    }

    #[test]
    fn reusing_a_client_id_with_changed_payload_is_rejected() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let sender = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        store
            .send_message(
                sender,
                recipient,
                client_id,
                "hello",
                "2026-01-02T03:04:05Z",
                None,
            )
            .expect("message should persist");

        assert!(matches!(
            store.send_message(
                sender,
                recipient,
                client_id,
                "changed",
                "2026-01-02T03:04:06Z",
                None
            ),
            Err(MessageStoreError::RequestIdConflict)
        ));
    }

    #[test]
    fn retry_after_delivery_returns_the_initial_pending_state() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let sender = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        let client_id = Uuid::new_v4();
        let first = store
            .send_message(
                sender,
                recipient,
                client_id,
                "hello",
                "2026-01-02T03:04:05Z",
                None,
            )
            .expect("message should persist");
        store
            .acknowledge(recipient, first.message.message_id)
            .expect("recipient ACK should succeed");

        let retry = store
            .send_message(
                sender,
                recipient,
                client_id,
                "hello",
                "2026-01-02T03:04:06Z",
                None,
            )
            .expect("retry after delivery should succeed");

        assert_eq!(retry.delivery_state, DeliveryState::Pending);
        assert_eq!(retry.message.message_id, first.message.message_id);
        assert_eq!(retry.message.sent_at, "2026-01-02T03:04:05Z");
    }

    #[test]
    fn acknowledgements_are_idempotent_and_recipient_scoped() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let sender = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        let message = store
            .send_message(
                sender,
                recipient,
                Uuid::new_v4(),
                "hello",
                "2026-01-02T03:04:05Z",
                None,
            )
            .expect("message should persist")
            .message;

        assert!(matches!(
            store.acknowledge(sender, message.message_id),
            Err(MessageStoreError::NotAllowed)
        ));
        store
            .acknowledge(recipient, message.message_id)
            .expect("recipient ACK should succeed");
        store
            .acknowledge(recipient, message.message_id)
            .expect("duplicate ACK should succeed");
    }
}
