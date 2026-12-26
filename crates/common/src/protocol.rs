//! Client-server protocol types and frame handling.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned, de::Deserializer};
use uuid::Uuid;

/// Maximum JSON payload size for a single frame.
pub const MAX_FRAME_SIZE: usize = 65_536;
/// Maximum nesting depth of a JSON frame.
pub const MAX_JSON_DEPTH: usize = 16;

/// Reads one length-prefixed JSON frame.
pub fn read_frame<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: Read,
    T: DeserializeOwned,
{
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(length));
    }

    let mut payload = vec![0; length];
    reader.read_exact(&mut payload)?;
    validate_json_depth(&payload)?;
    Ok(serde_json::from_slice(&payload)?)
}

/// Writes one length-prefixed JSON frame and flushes it.
pub fn write_frame<W, T>(writer: &mut W, value: &T) -> Result<(), FrameError>
where
    W: Write,
    T: Serialize,
{
    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(payload.len()));
    }
    validate_json_depth(&payload)?;

    let length = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge(payload.len()))?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads one length-prefixed JSON frame from an asynchronous stream.
pub async fn read_frame_async<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: tokio::io::AsyncRead + Unpin,
    T: DeserializeOwned,
{
    use tokio::io::AsyncReadExt;

    let mut header = [0; 4];
    reader.read_exact(&mut header).await?;
    let length = u32::from_be_bytes(header) as usize;
    if length > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(length));
    }

    let mut payload = vec![0; length];
    reader.read_exact(&mut payload).await?;
    validate_json_depth(&payload)?;
    Ok(serde_json::from_slice(&payload)?)
}

/// Writes one length-prefixed JSON frame to an asynchronous stream.
pub async fn write_frame_async<W, T>(writer: &mut W, value: &T) -> Result<(), FrameError>
where
    W: tokio::io::AsyncWrite + Unpin,
    T: Serialize,
{
    use tokio::io::AsyncWriteExt;

    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(payload.len()));
    }
    validate_json_depth(&payload)?;
    let length = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge(payload.len()))?;
    writer.write_all(&length.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

fn validate_json_depth(payload: &[u8]) -> Result<(), FrameError> {
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;

    for byte in payload {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match *byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return Err(FrameError::TooDeep);
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// A request sent by a client after TLS is established.
#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientRequest {
    /// Create an account and authenticate the connection.
    Register {
        request_id: Uuid,
        username: String,
        password: String,
    },
    /// Authenticate an existing account.
    Login {
        request_id: Uuid,
        username: String,
        password: String,
    },
    /// Persist a message for its named recipient.
    SendMessage {
        request_id: Uuid,
        client_message_id: Uuid,
        recipient: String,
        body: String,
        #[serde(deserialize_with = "deserialize_required_nullable")]
        reply_to: Option<Uuid>,
    },
    /// Confirm receipt of a message addressed to the authenticated user.
    AckMessage { request_id: Uuid, message_id: Uuid },
    /// Fetch an authorized, stably paginated message history.
    GetHistory {
        request_id: Uuid,
        #[serde(deserialize_with = "deserialize_required_nullable")]
        with_user: Option<String>,
        #[serde(deserialize_with = "deserialize_required_nullable")]
        before: Option<Uuid>,
        limit: u64,
    },
    /// Close the authenticated session.
    Logout { request_id: Uuid },
}

impl ClientRequest {
    /// Returns the request identifier shared by all request variants.
    pub fn request_id(&self) -> Uuid {
        match self {
            Self::Register { request_id, .. }
            | Self::Login { request_id, .. }
            | Self::SendMessage { request_id, .. }
            | Self::AckMessage { request_id, .. }
            | Self::GetHistory { request_id, .. }
            | Self::Logout { request_id } => *request_id,
        }
    }
}

fn deserialize_required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// A persisted message delivered to a recipient.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Message {
    /// Stable server-generated message identifier.
    pub message_id: Uuid,
    /// Authenticated sender's internal user identifier.
    pub sender_id: Uuid,
    /// Recipient's internal user identifier.
    pub recipient_id: Uuid,
    /// Plain UTF-8 message body.
    pub body: String,
    /// Server-assigned UTC RFC 3339 timestamp.
    pub sent_at: String,
    /// Optional target message identifier reserved for T06 reply handling.
    pub reply_to: Option<Uuid>,
}

/// Stable application error codes from the SSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// Invalid or incomplete request.
    InvalidRequest,
    /// Protected operation before authentication.
    AuthRequired,
    /// Unknown username or incorrect password.
    AuthFailed,
    /// Username already exists after normalization.
    UsernameTaken,
    /// Named recipient does not exist.
    RecipientNotFound,
    /// Message identifier does not exist.
    MessageNotFound,
    /// User is not authorized for the requested message.
    NotAllowed,
    /// Message body exceeds the allowed size.
    MessageTooLarge,
    /// Idempotency key was reused with different request data.
    RequestIdConflict,
    /// Connection has reached its active request limit.
    TooManyRequests,
    /// A rate limit bucket is empty.
    RateLimited,
    /// Operation failed without exposing internal details.
    InternalError,
}

impl ErrorCode {
    /// Returns the stable wire representation of the error code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "INVALID_REQUEST",
            Self::AuthRequired => "AUTH_REQUIRED",
            Self::AuthFailed => "AUTH_FAILED",
            Self::UsernameTaken => "USERNAME_TAKEN",
            Self::RecipientNotFound => "RECIPIENT_NOT_FOUND",
            Self::MessageNotFound => "MESSAGE_NOT_FOUND",
            Self::NotAllowed => "NOT_ALLOWED",
            Self::MessageTooLarge => "MESSAGE_TOO_LARGE",
            Self::RequestIdConflict => "REQUEST_ID_CONFLICT",
            Self::TooManyRequests => "TOO_MANY_REQUESTS",
            Self::RateLimited => "RATE_LIMITED",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }
}

/// Safe error payload returned to a client.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ErrorPayload {
    /// Stable error code.
    pub code: ErrorCode,
    /// Safe user-facing explanation.
    pub message: String,
}

/// A server response or online delivery event.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum ServerFrame {
    /// Final response to one request.
    #[serde(rename = "response")]
    Response {
        /// Request being completed.
        request_id: Uuid,
        /// Whether the operation succeeded.
        ok: bool,
        /// Result object on success.
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        /// Safe error details on failure.
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<ErrorPayload>,
    },
    /// Message event delivered to an online recipient.
    #[serde(rename = "event")]
    Event {
        /// Unique event identifier.
        event_id: Uuid,
        /// Event name from the transport contract.
        event: String,
        /// Delivered message payload.
        message: Message,
    },
}

impl ServerFrame {
    /// Creates a successful response with a result object.
    pub fn success(request_id: Uuid, result: serde_json::Value) -> Self {
        Self::Response {
            request_id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Creates a safe error response.
    pub fn failure(request_id: Uuid, code: ErrorCode, message: &'static str) -> Self {
        Self::Response {
            request_id,
            ok: false,
            result: None,
            error: Some(ErrorPayload {
                code,
                message: message.to_owned(),
            }),
        }
    }

    /// Creates a message delivery event.
    pub fn message_delivery(message: Message) -> Self {
        Self::Event {
            event_id: Uuid::new_v4(),
            event: "message_delivery".to_owned(),
            message,
        }
    }
}

/// Errors returned by the frame codec.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// An I/O error interrupted frame transfer.
    #[error("frame I/O failed")]
    Io(#[from] io::Error),
    /// The frame payload was larger than the contract limit.
    #[error("frame payload of {0} bytes exceeds the limit")]
    TooLarge(usize),
    /// The payload was not valid JSON for the requested type.
    #[error("frame payload is invalid JSON")]
    Json(#[from] serde_json::Error),
    /// JSON nesting exceeded the contract maximum.
    #[error("frame JSON nesting exceeds the limit")]
    TooDeep,
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, Read};

    use serde::{Deserialize, Serialize};
    use uuid::Uuid;

    use super::{
        ClientRequest, FrameError, MAX_FRAME_SIZE, MAX_JSON_DEPTH, read_frame, write_frame,
    };

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Message {
        text: String,
    }

    struct Fragmented<R>(R);

    impl<R: Read> Read for Fragmented<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let length = buf.len().min(2);
            self.0.read(&mut buf[..length])
        }
    }

    #[test]
    fn frame_round_trip_handles_fragmented_reads_and_combined_frames() {
        let first = Message {
            text: "hello 🌍".into(),
        };
        let second = Message {
            text: "second".into(),
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &first).expect("first frame should write");
        write_frame(&mut bytes, &second).expect("second frame should write");

        let mut reader = Fragmented(Cursor::new(bytes));
        assert_eq!(read_frame::<_, Message>(&mut reader).unwrap(), first);
        assert_eq!(read_frame::<_, Message>(&mut reader).unwrap(), second);
    }

    #[test]
    fn oversized_frame_is_rejected_before_payload_read() {
        let mut bytes = Cursor::new(((MAX_FRAME_SIZE + 1) as u32).to_be_bytes());
        assert!(matches!(
            read_frame::<_, Message>(&mut bytes),
            Err(FrameError::TooLarge(size)) if size == MAX_FRAME_SIZE + 1
        ));
        assert_eq!(bytes.position(), 4);
    }

    #[test]
    fn oversized_json_is_rejected_before_writing() {
        let message = Message {
            text: "x".repeat(MAX_FRAME_SIZE),
        };
        let mut output = Vec::new();
        assert!(matches!(
            write_frame(&mut output, &message),
            Err(FrameError::TooLarge(_))
        ));
        assert!(output.is_empty());
    }

    #[test]
    fn request_requires_nullable_reply_to_and_rejects_unknown_fields() {
        let valid = format!(
            "{{\"type\":\"send_message\",\"request_id\":\"{}\",\"client_message_id\":\"{}\",\"recipient\":\"bob\",\"body\":\"hello there\",\"reply_to\":null}}",
            Uuid::new_v4(),
            Uuid::new_v4()
        );
        assert!(serde_json::from_str::<ClientRequest>(&valid).is_ok());

        let missing_reply = valid.replace(",\"reply_to\":null", "");
        assert!(serde_json::from_str::<ClientRequest>(&missing_reply).is_err());

        let unknown_field = valid.replace(
            ",\"reply_to\":null",
            ",\"reply_to\":null,\"user_id\":\"spoofed\"",
        );
        assert!(serde_json::from_str::<ClientRequest>(&unknown_field).is_err());
    }

    #[test]
    fn history_request_requires_nullable_filter_and_cursor() {
        let valid = format!(
            "{{\"type\":\"get_history\",\"request_id\":\"{}\",\"with_user\":null,\"before\":null,\"limit\":101}}",
            Uuid::new_v4()
        );
        assert!(serde_json::from_str::<ClientRequest>(&valid).is_ok());
        assert!(
            serde_json::from_str::<ClientRequest>(&valid.replace(",\"before\":null", "")).is_err()
        );
        assert!(
            serde_json::from_str::<ClientRequest>(&valid.replace(",\"with_user\":null", ""))
                .is_err()
        );
    }

    #[test]
    fn frame_depth_is_limited_before_deserialization() {
        let payload = format!(
            "{}0{}",
            "[".repeat(MAX_JSON_DEPTH + 1),
            "]".repeat(MAX_JSON_DEPTH + 1)
        );
        let mut frame = Vec::new();
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(payload.as_bytes());
        assert!(matches!(
            read_frame::<_, serde_json::Value>(&mut Cursor::new(frame)),
            Err(FrameError::TooDeep)
        ));
    }
}
