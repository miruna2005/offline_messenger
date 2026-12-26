//! Durable message persistence and idempotent acknowledgements.

use std::path::Path;

use om_common::protocol::Message;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params, types::Type};
use uuid::Uuid;

/// A durable message creation result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendMessageResult {
    /// Full message sent to the recipient.
    pub message: Message,
    /// State at the original acceptance time.
    pub delivery_state: DeliveryState,
}

/// A page of messages in descending `(sent_at, message_id)` order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    /// Messages visible to the authenticated user.
    pub messages: Vec<Message>,
    /// Cursor for the next older page, when one exists.
    pub next_before: Option<Uuid>,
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
    /// History cursor does not belong to the requested user or conversation.
    #[error("history cursor is outside the requested conversation")]
    InvalidCursor,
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

    /// Derives the other conversation participant for an authorized reply.
    pub fn reply_recipient(
        &self,
        sender_id: Uuid,
        target_message_id: Uuid,
    ) -> Result<Uuid, MessageStoreError> {
        let participants = self
            .connection
            .query_row(
                "SELECT sender_id, recipient_id FROM messages WHERE message_id = ?1",
                [target_message_id.to_string()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((original_sender, original_recipient)) = participants else {
            return Err(MessageStoreError::NotFound);
        };
        let original_sender =
            Uuid::parse_str(&original_sender).map_err(|_| MessageStoreError::CorruptIdentifier)?;
        let original_recipient = Uuid::parse_str(&original_recipient)
            .map_err(|_| MessageStoreError::CorruptIdentifier)?;
        if sender_id == original_sender {
            Ok(original_recipient)
        } else if sender_id == original_recipient {
            Ok(original_sender)
        } else {
            // Treat inaccessible IDs like missing IDs to avoid disclosing messages.
            Err(MessageStoreError::NotFound)
        }
    }

    /// Lists pending messages for one recipient in stable ascending order.
    pub fn pending_messages(&self, recipient_id: Uuid) -> Result<Vec<Message>, MessageStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT message_id, sender_id, recipient_id, body, sent_at, reply_to
             FROM messages
             WHERE recipient_id = ?1 AND delivery_state = 'pending'
             ORDER BY sent_at ASC, message_id ASC",
        )?;
        let rows = statement.query_map([recipient_id.to_string()], message_from_row)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(MessageStoreError::Storage)
    }

    /// Returns one authorized history page, optionally scoped to a conversation.
    pub fn get_history(
        &self,
        user_id: Uuid,
        with_user_id: Option<Uuid>,
        before: Option<Uuid>,
        limit: u16,
    ) -> Result<HistoryPage, MessageStoreError> {
        if !(1..=100).contains(&limit) {
            return Err(MessageStoreError::InvalidCursor);
        }

        let cursor = before
            .map(|message_id| {
                self.connection
                    .query_row(
                        "SELECT message_id, sender_id, recipient_id, body, sent_at, reply_to
                         FROM messages WHERE message_id = ?1",
                        [message_id.to_string()],
                        message_from_row,
                    )
                    .optional()
                    .map_err(MessageStoreError::Storage)?
                    .ok_or(MessageStoreError::InvalidCursor)
            })
            .transpose()?;
        if let Some(message) = &cursor {
            let belongs_to_user = message.sender_id == user_id || message.recipient_id == user_id;
            let belongs_to_conversation = with_user_id.is_none_or(|other| {
                (message.sender_id == user_id && message.recipient_id == other)
                    || (message.recipient_id == user_id && message.sender_id == other)
            });
            if !belongs_to_user || !belongs_to_conversation {
                return Err(MessageStoreError::InvalidCursor);
            }
        }

        let cursor_id = cursor
            .as_ref()
            .map(|message| message.message_id.to_string());
        let cursor_time = cursor.as_ref().map(|message| message.sent_at.clone());
        let other_id = with_user_id.map(|id| id.to_string());
        let mut statement = self.connection.prepare(
            "SELECT message_id, sender_id, recipient_id, body, sent_at, reply_to
             FROM messages
             WHERE (sender_id = ?1 OR recipient_id = ?1)
               AND (?2 IS NULL OR
                    (sender_id = ?1 AND recipient_id = ?2) OR
                    (recipient_id = ?1 AND sender_id = ?2))
               AND (?3 IS NULL OR sent_at < ?4 OR (sent_at = ?4 AND message_id < ?3))
             ORDER BY sent_at DESC, message_id DESC
             LIMIT ?5",
        )?;
        let rows = statement.query_map(
            params![
                user_id.to_string(),
                other_id,
                cursor_id,
                cursor_time,
                i64::from(limit) + 1
            ],
            message_from_row,
        )?;
        let mut messages = rows.collect::<Result<Vec<_>, _>>()?;
        let has_more = messages.len() > usize::from(limit);
        if has_more {
            messages.pop();
        }
        let next_before = has_more
            .then(|| messages.last().map(|message| message.message_id))
            .flatten();
        Ok(HistoryPage {
            messages,
            next_before,
        })
    }
}

fn message_from_row(row: &Row<'_>) -> rusqlite::Result<Message> {
    let parse_id = |index, value: String| {
        Uuid::parse_str(&value).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
        })
    };
    let message_id = parse_id(0, row.get(0)?)?;
    let sender_id = parse_id(1, row.get(1)?)?;
    let recipient_id = parse_id(2, row.get(2)?)?;
    let reply_to = row
        .get::<_, Option<String>>(5)?
        .map(|value| parse_id(5, value))
        .transpose()?;
    Ok(Message {
        message_id,
        sender_id,
        recipient_id,
        body: row.get(3)?,
        sent_at: row.get(4)?,
        reply_to,
    })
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

    #[test]
    fn pending_messages_are_returned_in_stable_order() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let sender = Uuid::new_v4();
        let recipient = Uuid::new_v4();
        for (body, sent_at) in [
            ("first", "2026-01-02T03:04:05Z"),
            ("second", "2026-01-02T03:04:06Z"),
        ] {
            store
                .send_message(sender, recipient, Uuid::new_v4(), body, sent_at, None)
                .expect("message should persist");
        }
        let pending = store
            .pending_messages(recipient)
            .expect("pending messages should load");
        assert_eq!(
            pending
                .iter()
                .map(|message| message.body.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        store
            .acknowledge(recipient, pending[0].message_id)
            .expect("message should be acknowledged");
        assert_eq!(
            store
                .pending_messages(recipient)
                .expect("pending messages should reload")
                .len(),
            1
        );
    }

    #[test]
    fn history_paginates_stably_and_rejects_out_of_scope_cursors() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let alice = Uuid::new_v4();
        let bob = Uuid::new_v4();
        let carol = Uuid::new_v4();
        let mut ids = Vec::new();
        for (recipient_id, body, sent_at) in [
            (bob, "one", "2026-01-02T03:04:05Z"),
            (bob, "two", "2026-01-02T03:04:06Z"),
            (bob, "three", "2026-01-02T03:04:07Z"),
            (carol, "other conversation", "2026-01-02T03:04:08Z"),
        ] {
            ids.push(
                store
                    .send_message(alice, recipient_id, Uuid::new_v4(), body, sent_at, None)
                    .expect("message should persist")
                    .message
                    .message_id,
            );
        }
        store
            .send_message(
                bob,
                alice,
                Uuid::new_v4(),
                "incoming",
                "2026-01-02T03:04:04Z",
                None,
            )
            .expect("incoming message should persist");

        let first = store
            .get_history(alice, Some(bob), None, 2)
            .expect("first history page should load");
        assert_eq!(first.messages.len(), 2);
        assert_eq!(first.messages[0].body, "three");
        assert_eq!(first.messages[1].body, "two");
        assert_eq!(first.next_before, Some(first.messages[1].message_id));

        let second = store
            .get_history(alice, Some(bob), first.next_before, 2)
            .expect("second history page should load");
        assert_eq!(second.messages.len(), 2);
        assert_eq!(second.messages[0].body, "one");
        assert_eq!(second.messages[1].body, "incoming");
        assert_eq!(second.next_before, None);
        assert!(second.messages[1].sender_id == bob);

        assert!(matches!(
            store.get_history(alice, Some(bob), Some(ids[3]), 2),
            Err(MessageStoreError::InvalidCursor)
        ));
        assert!(matches!(
            store.get_history(carol, None, Some(ids[0]), 2),
            Err(MessageStoreError::InvalidCursor)
        ));
    }

    #[test]
    fn reply_recipient_is_derived_for_either_participant_only() {
        let mut store = MessageStore::in_memory().expect("message database should open");
        let alice = Uuid::new_v4();
        let bob = Uuid::new_v4();
        let outsider = Uuid::new_v4();
        let message = store
            .send_message(
                alice,
                bob,
                Uuid::new_v4(),
                "target",
                "2026-01-02T03:04:05Z",
                None,
            )
            .expect("target message should persist")
            .message;

        assert_eq!(
            store
                .reply_recipient(alice, message.message_id)
                .expect("sender should be able to reply"),
            bob
        );
        assert_eq!(
            store
                .reply_recipient(bob, message.message_id)
                .expect("recipient should be able to reply"),
            alice
        );
        assert!(matches!(
            store.reply_recipient(outsider, message.message_id),
            Err(MessageStoreError::NotFound)
        ));
        assert!(matches!(
            store.reply_recipient(alice, Uuid::new_v4()),
            Err(MessageStoreError::NotFound)
        ));
    }
}
