//! Authenticated online messaging application state and request handling.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use om_common::protocol::{ClientRequest, ErrorCode, ServerFrame};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::account::{AccountError, AccountStore, User};
use crate::messages::{MessageStore, MessageStoreError};
use crate::rate_limit::{BucketKey, RateLimiter};

type OnlineConnections = HashMap<Uuid, HashMap<Uuid, UnboundedSender<ServerFrame>>>;

/// Shared state used by online connection handlers.
#[derive(Clone)]
pub struct AppState {
    accounts: Arc<Mutex<AccountStore>>,
    messages: Arc<Mutex<MessageStore>>,
    online: Arc<Mutex<OnlineConnections>>,
    rate_limiter: Arc<Mutex<RateLimiter>>,
}

/// Per-connection authenticated identity and rate limit keys.
#[derive(Debug)]
pub struct Session {
    /// Connection identifier used for online routing and per-connection limits.
    pub connection_id: Uuid,
    /// TCP peer IP observed by the server.
    pub peer_ip: IpAddr,
    /// Authenticated account identity, if established.
    pub user: Option<User>,
}

/// Result of processing one request.
#[derive(Debug, Clone, PartialEq)]
pub struct HandledRequest {
    /// Protocol response to return to the client.
    pub response: ServerFrame,
    /// Whether the connection should close after sending the response.
    pub close_connection: bool,
}

impl AppState {
    /// Opens account and message stores at the same SQLite path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppStateError> {
        let accounts = AccountStore::open(path.as_ref()).map_err(AppStateError::Account)?;
        let messages = MessageStore::open(path).map_err(AppStateError::Messages)?;
        Ok(Self::from_stores(accounts, messages))
    }

    /// Creates isolated in-memory stores for tests.
    pub fn in_memory() -> Result<Self, AppStateError> {
        let accounts = AccountStore::in_memory().map_err(AppStateError::Account)?;
        let messages = MessageStore::in_memory().map_err(AppStateError::Messages)?;
        Ok(Self::from_stores(accounts, messages))
    }

    pub(crate) fn from_stores(accounts: AccountStore, messages: MessageStore) -> Self {
        Self {
            accounts: Arc::new(Mutex::new(accounts)),
            messages: Arc::new(Mutex::new(messages)),
            online: Arc::new(Mutex::new(HashMap::new())),
            rate_limiter: Arc::new(Mutex::new(RateLimiter::default())),
        }
    }

    /// Applies every rate bucket relevant to a request rejected before dispatch.
    pub(crate) fn consume_request_limits(
        &self,
        session: &Session,
        request: &ClientRequest,
        now: Instant,
    ) -> Result<bool, AppStateError> {
        let keys = request_bucket_keys(session, request);
        self.rate_limiter
            .lock()
            .map(|mut limiter| !limiter.allow(&keys, now))
            .map_err(|_| AppStateError::Lock)
    }

    /// Processes one decoded request and registers or routes online events.
    pub fn handle_request(
        &self,
        session: &mut Session,
        request: ClientRequest,
        events: &UnboundedSender<ServerFrame>,
        now: Instant,
        server_time: time::OffsetDateTime,
    ) -> HandledRequest {
        let request_id = request.request_id();
        match self.consume_request_limits(session, &request, now) {
            Ok(true) => return failure(request_id, ErrorCode::RateLimited, "Rate limit exceeded."),
            Ok(false) => {}
            Err(_) => {
                return failure(
                    request_id,
                    ErrorCode::InternalError,
                    "Internal server error.",
                );
            }
        }
        if request_id.get_version_num() != 4 {
            return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
        }

        match request {
            ClientRequest::Register {
                username, password, ..
            } => {
                if session.user.is_some() {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                let result = self
                    .accounts
                    .lock()
                    .map_err(|_| AppStateError::Lock)
                    .and_then(|accounts| {
                        accounts
                            .create_user_at(&username, &password, server_time.unix_timestamp())
                            .map_err(AppStateError::Account)
                    });
                match result {
                    Ok(user) => {
                        if self
                            .set_authenticated_user(session, user.clone(), events)
                            .is_err()
                        {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                        success(
                            request_id,
                            serde_json::json!({"user_id": user.user_id, "username": user.username}),
                        )
                    }
                    Err(AppStateError::Account(AccountError::UsernameTaken)) => failure(
                        request_id,
                        ErrorCode::UsernameTaken,
                        "Username is already registered.",
                    ),
                    Err(AppStateError::Account(
                        AccountError::InvalidUsername | AccountError::InvalidPassword,
                    )) => failure(request_id, ErrorCode::InvalidRequest, "Invalid request."),
                    Err(_) => failure(
                        request_id,
                        ErrorCode::InternalError,
                        "Internal server error.",
                    ),
                }
            }
            ClientRequest::Login {
                username, password, ..
            } => {
                if session.user.is_some() {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                let result = self
                    .accounts
                    .lock()
                    .map_err(|_| AppStateError::Lock)
                    .and_then(|accounts| {
                        if !accounts
                            .verify_password(&username, &password)
                            .map_err(AppStateError::Account)?
                        {
                            return Err(AppStateError::AuthenticationFailed);
                        }
                        accounts
                            .find_user_by_username(&username)
                            .map_err(AppStateError::Account)?
                            .ok_or(AppStateError::AuthenticationFailed)
                    });
                match result {
                    Ok(user) => {
                        if self
                            .set_authenticated_user(session, user.clone(), events)
                            .is_err()
                        {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                        success(
                            request_id,
                            serde_json::json!({"user_id": user.user_id, "username": user.username}),
                        )
                    }
                    Err(AppStateError::AuthenticationFailed) => failure(
                        request_id,
                        ErrorCode::AuthFailed,
                        "Username or password is invalid.",
                    ),
                    Err(_) => failure(
                        request_id,
                        ErrorCode::InternalError,
                        "Internal server error.",
                    ),
                }
            }
            ClientRequest::SendMessage {
                client_message_id,
                recipient,
                body,
                reply_to,
                ..
            } => {
                let Some(sender) = session.user.as_ref() else {
                    return failure(
                        request_id,
                        ErrorCode::AuthRequired,
                        "Authentication required.",
                    );
                };
                if client_message_id.get_version_num() != 4
                    || reply_to.is_some_and(|message_id| message_id.get_version_num() != 4)
                {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                if body.len() > 8_192 {
                    return failure(
                        request_id,
                        ErrorCode::MessageTooLarge,
                        "Message is too large.",
                    );
                }
                if body.trim().is_empty()
                    || om_common::validation::validate_username(&recipient).is_err()
                {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                let recipient_id = if let Some(target_message_id) = reply_to {
                    match self
                        .messages
                        .lock()
                        .map_err(|_| AppStateError::Lock)
                        .and_then(|messages| {
                            messages
                                .reply_recipient(sender.user_id, target_message_id)
                                .map_err(AppStateError::Messages)
                        }) {
                        Ok(recipient_id) => recipient_id,
                        Err(AppStateError::Messages(MessageStoreError::NotFound)) => {
                            return failure(
                                request_id,
                                ErrorCode::MessageNotFound,
                                "Reply target was not found.",
                            );
                        }
                        Err(_) => {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                    }
                } else {
                    match self.accounts.lock() {
                        Ok(accounts) => match accounts.find_user_by_username(&recipient) {
                            Ok(Some(user)) => user.user_id,
                            Ok(None) => {
                                return failure(
                                    request_id,
                                    ErrorCode::RecipientNotFound,
                                    "Recipient was not found.",
                                );
                            }
                            Err(_) => {
                                return failure(
                                    request_id,
                                    ErrorCode::InternalError,
                                    "Internal server error.",
                                );
                            }
                        },
                        Err(_) => {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                    }
                };
                let sent_at =
                    match server_time.format(&time::format_description::well_known::Rfc3339) {
                        Ok(timestamp) => timestamp,
                        Err(_) => {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                    };
                let result = self
                    .messages
                    .lock()
                    .map_err(|_| AppStateError::Lock)
                    .and_then(|mut messages| {
                        messages
                            .send_message(
                                sender.user_id,
                                recipient_id,
                                client_message_id,
                                &body,
                                &sent_at,
                                reply_to,
                            )
                            .map_err(AppStateError::Messages)
                    });
                match result {
                    Ok(result) => {
                        let event = ServerFrame::message_delivery(result.message.clone());
                        if let Ok(online) = self.online.lock()
                            && let Some(connections) = online.get(&recipient_id)
                        {
                            for connection in connections.values() {
                                let _ = connection.send(event.clone());
                            }
                        }
                        success(
                            request_id,
                            serde_json::json!({
                                "message_id": result.message.message_id,
                                "sent_at": result.message.sent_at,
                                "delivery_state": result.delivery_state.as_str(),
                            }),
                        )
                    }
                    Err(AppStateError::Messages(MessageStoreError::RequestIdConflict)) => failure(
                        request_id,
                        ErrorCode::RequestIdConflict,
                        "Client message ID conflicts with existing request.",
                    ),
                    Err(AppStateError::Messages(MessageStoreError::NotFound)) => failure(
                        request_id,
                        ErrorCode::MessageNotFound,
                        "Reply target was not found.",
                    ),
                    Err(_) => failure(
                        request_id,
                        ErrorCode::InternalError,
                        "Internal server error.",
                    ),
                }
            }
            ClientRequest::AckMessage { message_id, .. } => {
                let Some(recipient) = session.user.as_ref() else {
                    return failure(
                        request_id,
                        ErrorCode::AuthRequired,
                        "Authentication required.",
                    );
                };
                if message_id.get_version_num() != 4 {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                let result = self
                    .messages
                    .lock()
                    .map_err(|_| AppStateError::Lock)
                    .and_then(|mut messages| {
                        messages
                            .acknowledge(recipient.user_id, message_id)
                            .map_err(AppStateError::Messages)
                    });
                match result {
                    Ok(()) => success(
                        request_id,
                        serde_json::json!({
                            "message_id": message_id,
                            "delivery_state": "delivered",
                        }),
                    ),
                    Err(AppStateError::Messages(MessageStoreError::NotFound)) => failure(
                        request_id,
                        ErrorCode::MessageNotFound,
                        "Message was not found.",
                    ),
                    Err(AppStateError::Messages(MessageStoreError::NotAllowed)) => failure(
                        request_id,
                        ErrorCode::NotAllowed,
                        "Operation is not allowed.",
                    ),
                    Err(_) => failure(
                        request_id,
                        ErrorCode::InternalError,
                        "Internal server error.",
                    ),
                }
            }
            ClientRequest::GetHistory {
                with_user,
                before,
                limit,
                ..
            } => {
                let Some(user) = session.user.as_ref() else {
                    return failure(
                        request_id,
                        ErrorCode::AuthRequired,
                        "Authentication required.",
                    );
                };
                if !(1..=100).contains(&limit)
                    || before.is_some_and(|message_id| message_id.get_version_num() != 4)
                    || with_user.as_deref().is_some_and(|username| {
                        om_common::validation::validate_username(username).is_err()
                    })
                {
                    return failure(request_id, ErrorCode::InvalidRequest, "Invalid request.");
                }
                let with_user_id = match with_user {
                    Some(username) => match self.accounts.lock() {
                        Ok(accounts) => match accounts.find_user_by_username(&username) {
                            Ok(Some(other)) => Some(other.user_id),
                            Ok(None) => {
                                return failure(
                                    request_id,
                                    ErrorCode::RecipientNotFound,
                                    "User was not found.",
                                );
                            }
                            Err(_) => {
                                return failure(
                                    request_id,
                                    ErrorCode::InternalError,
                                    "Internal server error.",
                                );
                            }
                        },
                        Err(_) => {
                            return failure(
                                request_id,
                                ErrorCode::InternalError,
                                "Internal server error.",
                            );
                        }
                    },
                    None => None,
                };
                let result = self
                    .messages
                    .lock()
                    .map_err(|_| AppStateError::Lock)
                    .and_then(|messages| {
                        messages
                            .get_history(user.user_id, with_user_id, before, limit as u16)
                            .map_err(AppStateError::Messages)
                    });
                match result {
                    Ok(page) => success(
                        request_id,
                        serde_json::json!({
                            "messages": page.messages,
                            "next_before": page.next_before,
                        }),
                    ),
                    Err(AppStateError::Messages(MessageStoreError::InvalidCursor)) => failure(
                        request_id,
                        ErrorCode::InvalidRequest,
                        "Invalid history cursor.",
                    ),
                    Err(_) => failure(
                        request_id,
                        ErrorCode::InternalError,
                        "Internal server error.",
                    ),
                }
            }
            ClientRequest::Logout { .. } => {
                if session.user.is_none() {
                    return failure(
                        request_id,
                        ErrorCode::AuthRequired,
                        "Authentication required.",
                    );
                }
                HandledRequest {
                    response: ServerFrame::success(request_id, serde_json::json!({})),
                    close_connection: true,
                }
            }
        }
    }

    /// Removes a disconnected connection from the online registry.
    pub fn disconnect(&self, session: &Session) {
        let Some(user) = &session.user else {
            return;
        };
        if let Ok(mut online) = self.online.lock()
            && let Some(connections) = online.get_mut(&user.user_id)
        {
            connections.remove(&session.connection_id);
            if connections.is_empty() {
                online.remove(&user.user_id);
            }
        }
    }

    pub(crate) fn set_authenticated_user(
        &self,
        session: &mut Session,
        user: User,
        events: &UnboundedSender<ServerFrame>,
    ) -> Result<(), AppStateError> {
        let mut online = self.online.lock().map_err(|_| AppStateError::Lock)?;
        let pending = self
            .messages
            .lock()
            .map_err(|_| AppStateError::Lock)?
            .pending_messages(user.user_id)
            .map_err(AppStateError::Messages)?;
        online
            .entry(user.user_id)
            .or_default()
            .insert(session.connection_id, events.clone());
        for message in pending {
            let _ = events.send(ServerFrame::message_delivery(message));
        }
        session.user = Some(user);
        Ok(())
    }
}

fn request_bucket_keys(session: &Session, request: &ClientRequest) -> Vec<BucketKey> {
    let mut keys = vec![BucketKey::Connection(session.connection_id)];
    match request {
        ClientRequest::Register { .. } | ClientRequest::Login { .. } => {
            keys.push(BucketKey::AuthenticationIp(session.peer_ip));
        }
        ClientRequest::SendMessage { .. } => {
            if let Some(user) = &session.user {
                keys.push(BucketKey::Sender(user.user_id));
            }
        }
        ClientRequest::AckMessage { .. }
        | ClientRequest::GetHistory { .. }
        | ClientRequest::Logout { .. } => {}
    }
    keys
}

/// Errors while initializing shared application state.
#[derive(Debug, thiserror::Error)]
pub enum AppStateError {
    /// Account storage could not be initialized.
    #[error("account storage initialization failed")]
    Account(#[source] AccountError),
    /// Message storage could not be initialized.
    #[error("message storage initialization failed")]
    Messages(#[source] MessageStoreError),
    /// A shared state mutex is poisoned.
    #[error("application state lock is unavailable")]
    Lock,
    /// Credentials did not authenticate.
    #[error("authentication failed")]
    AuthenticationFailed,
}

fn success(request_id: Uuid, result: serde_json::Value) -> HandledRequest {
    HandledRequest {
        response: ServerFrame::success(request_id, result),
        close_connection: false,
    }
}

fn failure(request_id: Uuid, code: ErrorCode, message: &'static str) -> HandledRequest {
    HandledRequest {
        response: ServerFrame::failure(request_id, code, message),
        close_connection: false,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Instant;

    use om_common::protocol::{ClientRequest, ErrorCode, ServerFrame};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use super::{AppState, Session};

    fn session() -> Session {
        Session {
            connection_id: Uuid::new_v4(),
            peer_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            user: None,
        }
    }

    fn fixed_server_time() -> time::OffsetDateTime {
        time::OffsetDateTime::from_unix_timestamp(1_700_000_000)
            .expect("fixed timestamp should be valid")
    }

    #[test]
    fn register_and_login_bind_one_authenticated_identity() {
        let app = AppState::in_memory().expect("application stores should open");
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut connection = session();
        let request_id = Uuid::new_v4();
        let registered = app.handle_request(
            &mut connection,
            ClientRequest::Register {
                request_id,
                username: "Alice_7".into(),
                password: "correct horse battery".into(),
            },
            &events,
            Instant::now(),
            fixed_server_time(),
        );
        assert!(matches!(
            registered.response,
            ServerFrame::Response { ok: true, .. }
        ));
        let user_id = connection
            .user
            .as_ref()
            .expect("register should authenticate the connection")
            .user_id;

        let second_login = app.handle_request(
            &mut connection,
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "Alice_7".into(),
                password: "correct horse battery".into(),
            },
            &events,
            Instant::now(),
            fixed_server_time(),
        );
        assert!(matches!(
            second_login.response,
            ServerFrame::Response {
                ok: false,
                error: Some(ref error),
                ..
            } if error.code == ErrorCode::InvalidRequest
        ));
        assert_eq!(
            connection.user.as_ref().map(|user| user.user_id),
            Some(user_id)
        );

        let duplicate = app.handle_request(
            &mut session(),
            ClientRequest::Register {
                request_id: Uuid::new_v4(),
                username: "ALICE_7".into(),
                password: "correct horse battery".into(),
            },
            &events,
            Instant::now(),
            fixed_server_time(),
        );
        assert!(matches!(
            duplicate.response,
            ServerFrame::Response {
                ok: false,
                error: Some(ref error),
                ..
            } if error.code == ErrorCode::UsernameTaken
        ));

        let mut fresh_connection = session();
        let login = app.handle_request(
            &mut fresh_connection,
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "alice_7".into(),
                password: "correct horse battery".into(),
            },
            &events,
            Instant::now(),
            fixed_server_time(),
        );
        assert!(matches!(
            login.response,
            ServerFrame::Response { ok: true, .. }
        ));

        let failed_login = app.handle_request(
            &mut session(),
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "unknown".into(),
                password: "incorrect password".into(),
            },
            &events,
            Instant::now(),
            fixed_server_time(),
        );
        assert!(matches!(
            failed_login.response,
            ServerFrame::Response {
                ok: false,
                error: Some(ref error),
                ..
            } if error.code == ErrorCode::AuthFailed
        ));
        let serialized =
            serde_json::to_string(&failed_login.response).expect("error response should serialize");
        assert!(!serialized.contains("incorrect password"));
    }

    #[test]
    fn protected_requests_require_authentication() {
        let app = AppState::in_memory().expect("application stores should open");
        let (events, _receiver) = mpsc::unbounded_channel();
        let cases = [
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "alice".into(),
                body: "hello there".into(),
                reply_to: None,
            },
            ClientRequest::AckMessage {
                request_id: Uuid::new_v4(),
                message_id: Uuid::new_v4(),
            },
            ClientRequest::GetHistory {
                request_id: Uuid::new_v4(),
                with_user: None,
                before: None,
                limit: 50,
            },
            ClientRequest::Logout {
                request_id: Uuid::new_v4(),
            },
        ];
        for request in cases {
            let result = app.handle_request(
                &mut session(),
                request,
                &events,
                Instant::now(),
                fixed_server_time(),
            );
            assert!(matches!(
                result.response,
                ServerFrame::Response {
                    ok: false,
                    error: Some(ref error),
                    ..
                } if error.code == ErrorCode::AuthRequired
            ));
        }
    }

    #[test]
    fn send_message_rejects_invalid_body_and_recipient_without_persisting() {
        let app = AppState::in_memory().expect("application stores should open");
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut connection = session();
        let now = Instant::now();
        let registered = app.handle_request(
            &mut connection,
            ClientRequest::Register {
                request_id: Uuid::new_v4(),
                username: "alice".into(),
                password: "correct horse battery".into(),
            },
            &events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            registered.response,
            ServerFrame::Response { ok: true, .. }
        ));

        for (recipient, body, expected) in [
            ("bob", "   ".to_owned(), ErrorCode::InvalidRequest),
            ("bob", "x".repeat(8_193), ErrorCode::MessageTooLarge),
            (
                "bad-name",
                "hello there".to_owned(),
                ErrorCode::InvalidRequest,
            ),
            (
                "missing",
                "hello there".to_owned(),
                ErrorCode::RecipientNotFound,
            ),
        ] {
            let result = app.handle_request(
                &mut connection,
                ClientRequest::SendMessage {
                    request_id: Uuid::new_v4(),
                    client_message_id: Uuid::new_v4(),
                    recipient: recipient.to_owned(),
                    body,
                    reply_to: None,
                },
                &events,
                now,
                fixed_server_time(),
            );
            assert!(matches!(
                result.response,
                ServerFrame::Response {
                    ok: false,
                    error: Some(ref error),
                    ..
                } if error.code == expected
            ));
        }
    }

    #[test]
    fn connection_rate_limit_rejects_requests_before_domain_work() {
        let app = AppState::in_memory().expect("application stores should open");
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut connection = session();
        let now = Instant::now();
        let register = app.handle_request(
            &mut connection,
            ClientRequest::Register {
                request_id: Uuid::new_v4(),
                username: "sender".into(),
                password: "correct horse battery".into(),
            },
            &events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            register.response,
            ServerFrame::Response { ok: true, .. }
        ));

        for _ in 0..29 {
            app.handle_request(
                &mut connection,
                ClientRequest::AckMessage {
                    request_id: Uuid::new_v4(),
                    message_id: Uuid::new_v4(),
                },
                &events,
                now,
                fixed_server_time(),
            );
        }
        let limited = app.handle_request(
            &mut connection,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "nobody".into(),
                body: "hello there".into(),
                reply_to: None,
            },
            &events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            limited.response,
            ServerFrame::Response {
                ok: false,
                error: Some(ref error),
                ..
            } if error.code == ErrorCode::RateLimited
        ));
    }

    #[test]
    fn pending_messages_are_replayed_after_login_until_acknowledged() {
        let app = AppState::in_memory().expect("application stores should open");
        let (alice_events, _alice_receiver) = mpsc::unbounded_channel();
        let (bob_events, mut bob_receiver) = mpsc::unbounded_channel();
        let now = Instant::now();
        let mut alice = session();
        let mut bob = session();
        for (connection, events, username) in [
            (&mut alice, &alice_events, "alice"),
            (&mut bob, &bob_events, "bob"),
        ] {
            let response = app.handle_request(
                connection,
                ClientRequest::Register {
                    request_id: Uuid::new_v4(),
                    username: username.into(),
                    password: "correct horse battery".into(),
                },
                events,
                now,
                fixed_server_time(),
            );
            assert!(matches!(
                response.response,
                ServerFrame::Response { ok: true, .. }
            ));
        }
        app.disconnect(&bob);

        let accepted = app.handle_request(
            &mut alice,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "bob".into(),
                body: "offline hello".into(),
                reply_to: None,
            },
            &alice_events,
            now,
            fixed_server_time(),
        );
        let message_id = match accepted.response {
            ServerFrame::Response {
                ok: true,
                result: Some(result),
                ..
            } => result["message_id"]
                .as_str()
                .expect("accepted message should include an ID")
                .parse::<Uuid>()
                .expect("message ID should be valid"),
            _ => panic!("offline message should be accepted"),
        };

        let (reconnected_events, mut reconnected_receiver) = mpsc::unbounded_channel();
        let mut reconnected_bob = session();
        let login = app.handle_request(
            &mut reconnected_bob,
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "bob".into(),
                password: "correct horse battery".into(),
            },
            &reconnected_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            login.response,
            ServerFrame::Response { ok: true, .. }
        ));
        let first_delivery_id = match reconnected_receiver.try_recv() {
            Ok(ServerFrame::Event { message, .. }) => message.message_id,
            _ => panic!("pending message should be delivered after login"),
        };
        assert_eq!(first_delivery_id, message_id);
        app.disconnect(&reconnected_bob);

        let (retry_events, mut retry_receiver) = mpsc::unbounded_channel();
        let mut retry_bob = session();
        let retry_login = app.handle_request(
            &mut retry_bob,
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "bob".into(),
                password: "correct horse battery".into(),
            },
            &retry_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            retry_login.response,
            ServerFrame::Response { ok: true, .. }
        ));
        assert!(matches!(
            retry_receiver.try_recv(),
            Ok(ServerFrame::Event { message, .. }) if message.message_id == first_delivery_id
        ));
        let ack = app.handle_request(
            &mut retry_bob,
            ClientRequest::AckMessage {
                request_id: Uuid::new_v4(),
                message_id,
            },
            &retry_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            ack.response,
            ServerFrame::Response { ok: true, .. }
        ));
        app.disconnect(&retry_bob);

        let (next_events, mut next_receiver) = mpsc::unbounded_channel();
        let mut next_bob = session();
        let login = app.handle_request(
            &mut next_bob,
            ClientRequest::Login {
                request_id: Uuid::new_v4(),
                username: "bob".into(),
                password: "correct horse battery".into(),
            },
            &next_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            login.response,
            ServerFrame::Response { ok: true, .. }
        ));
        assert!(next_receiver.try_recv().is_err());
        assert!(bob_receiver.try_recv().is_err());
    }

    #[test]
    fn history_is_authorized_and_validates_user_and_cursor() {
        let app = AppState::in_memory().expect("application stores should open");
        let (events, _receiver) = mpsc::unbounded_channel();
        let now = Instant::now();
        let mut alice = session();
        let mut bob = session();
        for (connection, username) in [(&mut alice, "alice"), (&mut bob, "bob")] {
            let response = app.handle_request(
                connection,
                ClientRequest::Register {
                    request_id: Uuid::new_v4(),
                    username: username.into(),
                    password: "correct horse battery".into(),
                },
                &events,
                now,
                fixed_server_time(),
            );
            assert!(matches!(
                response.response,
                ServerFrame::Response { ok: true, .. }
            ));
        }
        let sent = app.handle_request(
            &mut alice,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "bob".into(),
                body: "history body".into(),
                reply_to: None,
            },
            &events,
            now,
            fixed_server_time(),
        );
        let message_id: Uuid = match sent.response {
            ServerFrame::Response {
                result: Some(result),
                ..
            } => result["message_id"].as_str().unwrap().parse().unwrap(),
            _ => panic!("message should be accepted"),
        };
        let page = app.handle_request(
            &mut bob,
            ClientRequest::GetHistory {
                request_id: Uuid::new_v4(),
                with_user: Some("ALICE".into()),
                before: None,
                limit: 50,
            },
            &events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            page.response,
            ServerFrame::Response { ok: true, .. }
        ));

        for (with_user, before, limit, expected) in [
            (
                Some("missing".into()),
                None,
                50,
                ErrorCode::RecipientNotFound,
            ),
            (None, Some(Uuid::new_v4()), 50, ErrorCode::InvalidRequest),
            (None, None, 0, ErrorCode::InvalidRequest),
        ] {
            let result = app.handle_request(
                &mut bob,
                ClientRequest::GetHistory {
                    request_id: Uuid::new_v4(),
                    with_user,
                    before,
                    limit,
                },
                &events,
                now,
                fixed_server_time(),
            );
            assert!(matches!(
                result.response,
                ServerFrame::Response {
                    ok: false,
                    error: Some(ref error),
                    ..
                } if error.code == expected
            ));
        }
        assert_ne!(message_id, Uuid::nil());
    }

    #[test]
    fn pending_delivery_survives_server_state_restart() {
        let path = std::env::temp_dir().join(format!("om-server-{}.sqlite3", Uuid::new_v4()));
        let message_id: Uuid;
        {
            let app = AppState::open(&path).expect("file-backed application should open");
            let (events, _receiver) = mpsc::unbounded_channel();
            let now = Instant::now();
            let mut alice = session();
            let mut bob = session();
            for (connection, username) in [(&mut alice, "alice"), (&mut bob, "bob")] {
                app.handle_request(
                    connection,
                    ClientRequest::Register {
                        request_id: Uuid::new_v4(),
                        username: username.into(),
                        password: "correct horse battery".into(),
                    },
                    &events,
                    now,
                    fixed_server_time(),
                );
            }
            app.disconnect(&bob);
            let accepted = app.handle_request(
                &mut alice,
                ClientRequest::SendMessage {
                    request_id: Uuid::new_v4(),
                    client_message_id: Uuid::new_v4(),
                    recipient: "bob".into(),
                    body: "persist across restart".into(),
                    reply_to: None,
                },
                &events,
                now,
                fixed_server_time(),
            );
            message_id = match accepted.response {
                ServerFrame::Response {
                    result: Some(result),
                    ..
                } => result["message_id"].as_str().unwrap().parse().unwrap(),
                _ => panic!("offline message should be accepted"),
            };
        }

        {
            let app = AppState::open(&path).expect("application should reopen after restart");
            let (events, mut receiver) = mpsc::unbounded_channel();
            let mut bob = session();
            let login = app.handle_request(
                &mut bob,
                ClientRequest::Login {
                    request_id: Uuid::new_v4(),
                    username: "bob".into(),
                    password: "correct horse battery".into(),
                },
                &events,
                Instant::now(),
                fixed_server_time(),
            );
            assert!(matches!(
                login.response,
                ServerFrame::Response { ok: true, .. }
            ));
            assert!(matches!(
                receiver.try_recv(),
                Ok(ServerFrame::Event { message, .. })
                    if message.message_id == message_id && message.body == "persist across restart"
            ));
        }

        std::fs::remove_file(path).expect("temporary database should be removed");
    }

    #[test]
    fn replies_derive_the_other_participant_and_reject_inaccessible_targets() {
        let app = AppState::in_memory().expect("application stores should open");
        let (alice_events, mut alice_receiver) = mpsc::unbounded_channel();
        let (bob_events, mut bob_receiver) = mpsc::unbounded_channel();
        let (charlie_events, mut charlie_receiver) = mpsc::unbounded_channel();
        let now = Instant::now();
        let mut alice = session();
        let mut bob = session();
        let mut charlie = session();
        for (connection, events, username) in [
            (&mut alice, &alice_events, "alice"),
            (&mut bob, &bob_events, "bob"),
            (&mut charlie, &charlie_events, "charlie"),
        ] {
            let response = app.handle_request(
                connection,
                ClientRequest::Register {
                    request_id: Uuid::new_v4(),
                    username: username.into(),
                    password: "correct horse battery".into(),
                },
                events,
                now,
                fixed_server_time(),
            );
            assert!(matches!(
                response.response,
                ServerFrame::Response { ok: true, .. }
            ));
        }

        let target = app.handle_request(
            &mut alice,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "bob".into(),
                body: "original message".into(),
                reply_to: None,
            },
            &alice_events,
            now,
            fixed_server_time(),
        );
        let target_id = match target.response {
            ServerFrame::Response {
                result: Some(result),
                ..
            } => result["message_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
            _ => panic!("target message should be accepted"),
        };
        assert!(matches!(
            bob_receiver.try_recv(),
            Ok(ServerFrame::Event { message, .. }) if message.message_id == target_id
        ));

        let alice_reply = app.handle_request(
            &mut alice,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "charlie".into(),
                body: "reply from the author".into(),
                reply_to: Some(target_id),
            },
            &alice_events,
            now,
            fixed_server_time(),
        );
        let alice_reply_id = match alice_reply.response {
            ServerFrame::Response {
                ok: true,
                result: Some(result),
                ..
            } => result["message_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
            _ => panic!("reply should be accepted"),
        };
        assert!(matches!(
            bob_receiver.try_recv(),
            Ok(ServerFrame::Event { message, .. })
                if message.message_id == alice_reply_id && message.reply_to == Some(target_id)
        ));
        assert!(charlie_receiver.try_recv().is_err());

        let bob_reply = app.handle_request(
            &mut bob,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "alice".into(),
                body: "reply from the recipient".into(),
                reply_to: Some(target_id),
            },
            &bob_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            bob_reply.response,
            ServerFrame::Response { ok: true, .. }
        ));
        assert!(matches!(
            alice_receiver.try_recv(),
            Ok(ServerFrame::Event { message, .. }) if message.reply_to == Some(target_id)
        ));

        let inaccessible = app.handle_request(
            &mut charlie,
            ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: "alice".into(),
                body: "must not be created".into(),
                reply_to: Some(target_id),
            },
            &charlie_events,
            now,
            fixed_server_time(),
        );
        assert!(matches!(
            inaccessible.response,
            ServerFrame::Response {
                ok: false,
                error: Some(ref error),
                ..
            } if error.code == ErrorCode::MessageNotFound
        ));
        assert!(alice_receiver.try_recv().is_err());
        assert!(bob_receiver.try_recv().is_err());
        assert!(charlie_receiver.try_recv().is_err());
        let history = app
            .messages
            .lock()
            .expect("message store should remain available")
            .get_history(
                alice.user.as_ref().unwrap().user_id,
                Some(bob.user.as_ref().unwrap().user_id),
                None,
                100,
            )
            .expect("conversation history should load");
        assert_eq!(history.messages.len(), 3);
    }
}
