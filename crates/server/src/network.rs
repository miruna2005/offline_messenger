//! Asynchronous TLS connection handling for application frames.

use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use om_common::protocol::{
    ClientRequest, ErrorCode, ServerFrame, read_frame_async, write_frame_async,
};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

use crate::app::{AppState, HandledRequest, Session};

const MAX_ACTIVE_REQUESTS: usize = 128;
const INCOMING_BUFFER: usize = MAX_ACTIVE_REQUESTS + 1;

#[derive(Debug, Default)]
struct ActiveRequests(HashSet<Uuid>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestAdmission {
    Accepted,
    Duplicate,
    Full,
}

impl ActiveRequests {
    fn begin(&mut self, request_id: Uuid) -> RequestAdmission {
        if self.0.contains(&request_id) {
            return RequestAdmission::Duplicate;
        }
        if self.0.len() >= MAX_ACTIVE_REQUESTS {
            return RequestAdmission::Full;
        }
        self.0.insert(request_id);
        RequestAdmission::Accepted
    }

    fn finish(&mut self, request_id: Uuid) {
        self.0.remove(&request_id);
    }
}

/// Negotiates TLS and runs the application request loop for one client.
pub async fn run_connection(
    socket: TcpStream,
    peer: SocketAddr,
    acceptor: TlsAcceptor,
    state: AppState,
) {
    let stream = match acceptor.accept(socket).await {
        Ok(stream) => stream,
        Err(_) => return,
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (incoming_tx, mut incoming_rx) = mpsc::channel(INCOMING_BUFFER);
    let reader_task = tokio::spawn(async move {
        loop {
            let frame = read_frame_async::<_, ClientRequest>(&mut reader).await;
            let failed = frame.is_err();
            if incoming_tx.send(frame).await.is_err() || failed {
                break;
            }
        }
    });

    let connection_id = Uuid::new_v4();
    let (events_tx, mut events_rx) = mpsc::unbounded_channel();
    let (completions_tx, mut completions_rx) = mpsc::unbounded_channel();
    let session = Arc::new(Mutex::new(Session {
        connection_id,
        peer_ip: normalize_peer_ip(peer.ip()),
        user: None,
    }));
    let mut active_requests = ActiveRequests::default();
    let mut queued_requests = VecDeque::new();
    let mut deferred_events = VecDeque::new();
    let mut processing = false;

    'connection: loop {
        tokio::select! {
            incoming = incoming_rx.recv() => {
                match incoming {
                    Some(Ok(request)) => {
                        let request_id = request.request_id();
                        match active_requests.begin(request_id) {
                            RequestAdmission::Duplicate => {
                                let response = admission_failure(
                                    &state,
                                    &session,
                                    &request,
                                    request_id,
                                    ErrorCode::InvalidRequest,
                                    "Invalid request.",
                                );
                                if write_frame_async(&mut writer, &response).await.is_err() {
                                    break;
                                }
                                continue;
                            }
                            RequestAdmission::Full => {
                                let response = admission_failure(
                                    &state,
                                    &session,
                                    &request,
                                    request_id,
                                    ErrorCode::TooManyRequests,
                                    "Too many requests.",
                                );
                                if write_frame_async(&mut writer, &response).await.is_err() {
                                    break;
                                }
                                continue;
                            }
                            RequestAdmission::Accepted => {}
                        }
                        queued_requests.push_back(request);
                        start_next_request(
                            &mut queued_requests,
                            &mut processing,
                            state.clone(),
                            Arc::clone(&session),
                            events_tx.clone(),
                            completions_tx.clone(),
                        );
                    }
                    Some(Err(_)) | None => break,
                }
            }
            event = events_rx.recv() => {
                if let Some(event) = event {
                    if processing {
                        deferred_events.push_back(event);
                    } else if write_frame_async(&mut writer, &event).await.is_err() {
                        break;
                    }
                }
            }
            completion = completions_rx.recv() => {
                let Some((request_id, handled)) = completion else {
                    break;
                };
                active_requests.finish(request_id);
                if write_frame_async(&mut writer, &handled.response).await.is_err()
                    || handled.close_connection
                {
                    break;
                }
                processing = false;
                while let Some(event) = deferred_events.pop_front() {
                    if write_frame_async(&mut writer, &event).await.is_err() {
                        break 'connection;
                    }
                }
                start_next_request(
                    &mut queued_requests,
                    &mut processing,
                    state.clone(),
                    Arc::clone(&session),
                    events_tx.clone(),
                    completions_tx.clone(),
                );
            }
        }
    }

    reader_task.abort();
    if let Ok(session) = session.lock() {
        state.disconnect(&session);
    }
}

fn normalize_peer_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(address) => address
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(address)),
        IpAddr::V4(_) => ip,
    }
}

fn admission_failure(
    state: &AppState,
    session: &Arc<Mutex<Session>>,
    request: &ClientRequest,
    request_id: Uuid,
    code: ErrorCode,
    message: &'static str,
) -> ServerFrame {
    match session.lock() {
        Ok(session) => {
            match state.consume_request_limits(&session, request, std::time::Instant::now()) {
                Ok(true) => {
                    ServerFrame::failure(request_id, ErrorCode::RateLimited, "Rate limit exceeded.")
                }
                Ok(false) => ServerFrame::failure(request_id, code, message),
                Err(_) => ServerFrame::failure(
                    request_id,
                    ErrorCode::InternalError,
                    "Internal server error.",
                ),
            }
        }
        Err(_) => ServerFrame::failure(
            request_id,
            ErrorCode::InternalError,
            "Internal server error.",
        ),
    }
}

fn start_next_request(
    queue: &mut VecDeque<ClientRequest>,
    processing: &mut bool,
    state: AppState,
    session: Arc<Mutex<Session>>,
    events: mpsc::UnboundedSender<ServerFrame>,
    completions: mpsc::UnboundedSender<(Uuid, HandledRequest)>,
) {
    if *processing {
        return;
    }
    let Some(request) = queue.pop_front() else {
        return;
    };
    *processing = true;
    let request_id = request.request_id();
    tokio::task::spawn_blocking(move || {
        let handled = match session.lock() {
            Ok(mut session) => state.handle_request(
                &mut session,
                request,
                &events,
                std::time::Instant::now(),
                time::OffsetDateTime::now_utc(),
            ),
            Err(_) => HandledRequest {
                response: ServerFrame::failure(
                    request_id,
                    ErrorCode::InternalError,
                    "Internal server error.",
                ),
                close_connection: false,
            },
        };
        let _ = completions.send((request_id, handled));
    });
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Instant;

    use om_common::protocol::{ClientRequest, ServerFrame};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use crate::app::{AppState, Session};

    use super::{ActiveRequests, MAX_ACTIVE_REQUESTS, RequestAdmission, normalize_peer_ip};

    async fn connect_test_client(
        address: std::net::SocketAddr,
        config: std::sync::Arc<rustls::ClientConfig>,
    ) -> tokio_rustls::client::TlsStream<tokio::net::TcpStream> {
        let socket = tokio::net::TcpStream::connect(address)
            .await
            .expect("test client should connect");
        let server_name = "localhost"
            .to_owned()
            .try_into()
            .expect("test server name should be valid");
        tokio_rustls::TlsConnector::from(config)
            .connect(server_name, socket)
            .await
            .expect("test TLS should connect")
    }

    #[test]
    fn authenticated_online_sender_delivers_message_to_recipient_session() {
        let app = AppState::in_memory().expect("application stores should open");
        let (sender_events, _sender_receiver) = mpsc::unbounded_channel();
        let (recipient_events, mut recipient_receiver) = mpsc::unbounded_channel();
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let mut sender = Session {
            connection_id: Uuid::new_v4(),
            peer_ip: ip,
            user: None,
        };
        let mut recipient = Session {
            connection_id: Uuid::new_v4(),
            peer_ip: ip,
            user: None,
        };
        let sender_login_id = Uuid::new_v4();
        let recipient_login_id = Uuid::new_v4();
        let sender_result = app.handle_request(
            &mut sender,
            ClientRequest::Register {
                request_id: sender_login_id,
                username: "alice".into(),
                password: "correct horse battery".into(),
            },
            &sender_events,
            Instant::now(),
            time::OffsetDateTime::from_unix_timestamp(1_700_000_000)
                .expect("fixed timestamp should be valid"),
        );
        let recipient_result = app.handle_request(
            &mut recipient,
            ClientRequest::Register {
                request_id: recipient_login_id,
                username: "bob".into(),
                password: "correct horse battery".into(),
            },
            &recipient_events,
            Instant::now(),
            time::OffsetDateTime::from_unix_timestamp(1_700_000_000)
                .expect("fixed timestamp should be valid"),
        );
        assert!(matches!(
            sender_result.response,
            ServerFrame::Response { ok: true, .. }
        ));
        assert!(matches!(
            recipient_result.response,
            ServerFrame::Response { ok: true, .. }
        ));

        let send_id = Uuid::new_v4();
        let client_message_id = Uuid::new_v4();
        let accepted = app.handle_request(
            &mut sender,
            ClientRequest::SendMessage {
                request_id: send_id,
                client_message_id,
                recipient: "BOB".into(),
                body: "online hello".into(),
                reply_to: None,
            },
            &sender_events,
            Instant::now(),
            time::OffsetDateTime::from_unix_timestamp(1_700_000_000)
                .expect("fixed timestamp should be valid"),
        );
        assert!(matches!(
            accepted.response,
            ServerFrame::Response { ok: true, .. }
        ));
        let event = recipient_receiver
            .try_recv()
            .expect("online recipient should receive a message event");
        assert!(matches!(event, ServerFrame::Event { event, .. } if event == "message_delivery"));
    }

    #[test]
    fn request_window_rejects_duplicate_and_over_limit_ids() {
        let mut active = ActiveRequests::default();
        let mut first_id = Uuid::nil();
        for _ in 0..MAX_ACTIVE_REQUESTS {
            let request_id = Uuid::new_v4();
            if first_id.is_nil() {
                first_id = request_id;
            }
            assert_eq!(active.begin(request_id), RequestAdmission::Accepted);
        }
        assert_eq!(active.0.len(), MAX_ACTIVE_REQUESTS);
        assert_eq!(active.begin(first_id), RequestAdmission::Duplicate);
        assert_eq!(active.begin(Uuid::new_v4()), RequestAdmission::Full);
        active.finish(first_id);
        assert_eq!(active.begin(Uuid::new_v4()), RequestAdmission::Accepted);
    }

    #[test]
    fn normalizes_ipv4_mapped_ipv6_peer_addresses() {
        let mapped = "::ffff:192.0.2.7"
            .parse::<IpAddr>()
            .expect("mapped address should parse");
        let normalized = normalize_peer_ip(mapped);
        assert_eq!(normalized, "192.0.2.7".parse::<IpAddr>().unwrap());
    }

    #[tokio::test]
    async fn tls_clients_register_send_online_and_ack_idempotently() {
        use std::sync::Arc;

        use om_common::protocol::{read_frame_async, write_frame_async};
        use rcgen::generate_simple_self_signed;
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        use tokio::io::{AsyncRead, AsyncWrite};
        use tokio::net::TcpListener;

        async fn write_request<S>(stream: &mut S, request: &ClientRequest)
        where
            S: AsyncWrite + Unpin,
        {
            write_frame_async(stream, request)
                .await
                .expect("request frame should write");
        }

        async fn read_server_frame<S>(stream: &mut S) -> ServerFrame
        where
            S: AsyncRead + Unpin,
        {
            read_frame_async(stream)
                .await
                .expect("server frame should decode")
        }

        let generated = generate_simple_self_signed(vec!["localhost".into()])
            .expect("test certificate should be generated");
        let certificate = generated.cert.der().clone();
        let private_key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()));
        let server_config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 should be supported")
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], private_key)
        .expect("test server identity should be valid");
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config));

        let mut roots = rustls::RootCertStore::empty();
        roots.add(certificate).expect("test root should be valid");
        let client_config = Arc::new(
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("TLS 1.3 should be supported")
            .with_root_certificates(roots)
            .with_no_client_auth(),
        );

        let app = AppState::in_memory().expect("application stores should open");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test listener should bind");
        let address = listener
            .local_addr()
            .expect("test listener address should exist");
        let server_state = app.clone();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (socket, peer) = listener.accept().await.expect("test client should connect");
                tokio::spawn(super::run_connection(
                    socket,
                    peer,
                    acceptor.clone(),
                    server_state.clone(),
                ));
            }
        });

        let mut alice = connect_test_client(address, client_config.clone()).await;
        let mut bob = connect_test_client(address, client_config).await;
        for (stream, username) in [(&mut alice, "alice"), (&mut bob, "bob")] {
            write_request(
                stream,
                &ClientRequest::Register {
                    request_id: Uuid::new_v4(),
                    username: username.into(),
                    password: "correct horse battery".into(),
                },
            )
            .await;
            assert!(matches!(
                read_server_frame(stream).await,
                ServerFrame::Response { ok: true, .. }
            ));
        }

        let client_message_id = Uuid::new_v4();
        let first_request_id = Uuid::new_v4();
        let first_request = ClientRequest::SendMessage {
            request_id: first_request_id,
            client_message_id,
            recipient: "bob".into(),
            body: "online hello".into(),
            reply_to: None,
        };
        write_request(&mut alice, &first_request).await;
        let first_response = read_server_frame(&mut alice).await;
        let (first_message_id, first_sent_at) = match first_response {
            ServerFrame::Response {
                request_id,
                ok: true,
                result: Some(result),
                ..
            } if request_id == first_request_id => {
                assert_eq!(result["delivery_state"], "pending");
                (
                    result["message_id"]
                        .as_str()
                        .expect("message id should be a string")
                        .to_owned(),
                    result["sent_at"]
                        .as_str()
                        .expect("timestamp should be a string")
                        .to_owned(),
                )
            }
            _ => panic!("sender should receive a pending acceptance response"),
        };
        let first_event = read_server_frame(&mut bob).await;
        let first_event_message_id = match first_event {
            ServerFrame::Event { message, .. } => {
                assert_eq!(message.body, "online hello");
                message.message_id
            }
            _ => panic!("online recipient should receive a delivery event"),
        };
        assert_eq!(first_message_id, first_event_message_id.to_string());

        let first_ack_id = Uuid::new_v4();
        write_request(
            &mut bob,
            &ClientRequest::AckMessage {
                request_id: first_ack_id,
                message_id: first_event_message_id,
            },
        )
        .await;
        assert!(matches!(
            read_server_frame(&mut bob).await,
            ServerFrame::Response { request_id, ok: true, .. } if request_id == first_ack_id
        ));

        let retry_request_id = Uuid::new_v4();
        write_request(
            &mut alice,
            &ClientRequest::SendMessage {
                request_id: retry_request_id,
                client_message_id,
                recipient: "BOB".into(),
                body: "online hello".into(),
                reply_to: None,
            },
        )
        .await;
        let retry_response = read_server_frame(&mut alice).await;
        let retry_message_id = match retry_response {
            ServerFrame::Response {
                request_id,
                ok: true,
                result: Some(result),
                ..
            } if request_id == retry_request_id => {
                assert_eq!(result["sent_at"], first_sent_at);
                result["message_id"]
                    .as_str()
                    .expect("message id should be a string")
                    .to_owned()
            }
            _ => panic!("identical retry should return its original result"),
        };
        assert_eq!(retry_message_id, first_message_id);
        assert!(matches!(
            read_server_frame(&mut bob).await,
            ServerFrame::Event { message, .. } if message.message_id == first_event_message_id
        ));
        let duplicate_ack_id = Uuid::new_v4();
        write_request(
            &mut bob,
            &ClientRequest::AckMessage {
                request_id: duplicate_ack_id,
                message_id: first_event_message_id,
            },
        )
        .await;
        assert!(matches!(
            read_server_frame(&mut bob).await,
            ServerFrame::Response { request_id, ok: true, .. } if request_id == duplicate_ack_id
        ));

        let reply_request_id = Uuid::new_v4();
        write_request(
            &mut bob,
            &ClientRequest::SendMessage {
                request_id: reply_request_id,
                client_message_id: Uuid::new_v4(),
                recipient: "alice".into(),
                body: "TLS reply".into(),
                reply_to: Some(first_event_message_id),
            },
        )
        .await;
        assert!(matches!(
            read_server_frame(&mut bob).await,
            ServerFrame::Response { request_id, ok: true, .. } if request_id == reply_request_id
        ));
        assert!(matches!(
            read_server_frame(&mut alice).await,
            ServerFrame::Event { message, .. }
                if message.body == "TLS reply" && message.reply_to == Some(first_event_message_id)
        ));

        let history_request_id = Uuid::new_v4();
        write_request(
            &mut alice,
            &ClientRequest::GetHistory {
                request_id: history_request_id,
                with_user: Some("bob".into()),
                before: None,
                limit: 50,
            },
        )
        .await;
        assert!(matches!(
            read_server_frame(&mut alice).await,
            ServerFrame::Response {
                request_id,
                ok: true,
                result: Some(result),
                ..
            } if request_id == history_request_id && result["messages"].as_array().unwrap().len() == 2
        ));

        let logout_request_id = Uuid::new_v4();
        write_request(
            &mut bob,
            &ClientRequest::Logout {
                request_id: logout_request_id,
            },
        )
        .await;
        assert!(matches!(
            read_server_frame(&mut bob).await,
            ServerFrame::Response {
                request_id,
                ok: true,
                result: Some(result),
                ..
            } if request_id == logout_request_id && result == serde_json::json!({})
        ));
    }
}
