use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

use om_client::{MessageInbox, MessagingClient};
use om_common::protocol::{ClientRequest, Message, ServerFrame};
use uuid::Uuid;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = env::var("OM_SERVER_ADDR")?;
    let server_name = env::var("OM_SERVER_NAME")?;
    let ca_certificate = env::var("OM_SERVER_CA_CERT")?;
    let inbox_path = env::var_os("OM_CLIENT_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("offline_messenger_client.sqlite3"));

    let mut client = MessagingClient::connect(&address, &server_name, ca_certificate)?;
    let mut inbox = MessageInbox::open(inbox_path)?;
    let mut username = None;
    println!(
        "Commands: register <user>, login <user>, send <user> <text>, reply <message-id> <text>, history [user], logout, quit"
    );

    let stdin = io::stdin();
    let mut line = String::new();
    loop {
        process_buffered_events(&mut client, &mut inbox)?;
        print!("om> ");
        io::stdout().flush()?;
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        let command = line.trim_end_matches(['\r', '\n']).trim();
        if command.is_empty() {
            continue;
        }

        if let Some((action, requested_username)) = command.split_once(' ')
            && matches!(action, "register" | "login")
        {
            if requested_username.trim().is_empty() {
                println!("Usage: {action} <username>");
                continue;
            }
            print!("Password: ");
            io::stdout().flush()?;
            let mut password = String::new();
            stdin.read_line(&mut password)?;
            let password = password.trim_end_matches(['\r', '\n']).to_owned();
            let request = if action == "register" {
                ClientRequest::Register {
                    request_id: Uuid::new_v4(),
                    username: requested_username.trim().to_owned(),
                    password,
                }
            } else {
                ClientRequest::Login {
                    request_id: Uuid::new_v4(),
                    username: requested_username.trim().to_owned(),
                    password,
                }
            };
            let response = client.send_request(&request)?;
            if response_succeeded(&response) {
                username = Some(requested_username.trim().to_owned());
            }
            print_response(&response);
            continue;
        }

        if let Some(arguments) = command.strip_prefix("send ") {
            let Some((recipient, body)) = arguments.split_once(' ') else {
                println!("Usage: send <user> <text>");
                continue;
            };
            let response = client.send_request(&ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: recipient.to_owned(),
                body: body.to_owned(),
                reply_to: None,
            })?;
            print_response(&response);
            continue;
        }

        if let Some(arguments) = command.strip_prefix("reply ") {
            let Some((message_id, body)) = arguments.split_once(' ') else {
                println!("Usage: reply <message-id> <text>");
                continue;
            };
            let Ok(message_id) = Uuid::parse_str(message_id) else {
                println!("Message ID is invalid.");
                continue;
            };
            let Some(recipient_hint) = username.as_ref() else {
                println!("Login or register before replying.");
                continue;
            };
            let response = client.send_request(&ClientRequest::SendMessage {
                request_id: Uuid::new_v4(),
                client_message_id: Uuid::new_v4(),
                recipient: recipient_hint.clone(),
                body: body.to_owned(),
                reply_to: Some(message_id),
            })?;
            print_response(&response);
            continue;
        }

        if command == "history" || command.starts_with("history ") {
            let with_user = command
                .strip_prefix("history")
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            show_history(&mut client, &mut inbox, with_user)?;
            continue;
        }

        if command == "logout" {
            let response = client.send_request(&ClientRequest::Logout {
                request_id: Uuid::new_v4(),
            })?;
            print_response(&response);
            break;
        }

        if command == "quit" {
            if username.is_some() {
                let response = client.send_request(&ClientRequest::Logout {
                    request_id: Uuid::new_v4(),
                })?;
                print_response(&response);
            }
            break;
        }

        println!("Unknown command. Use register, login, send, reply, history, logout, or quit.");
    }
    Ok(())
}

fn show_history(
    client: &mut MessagingClient,
    inbox: &mut MessageInbox,
    with_user: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut before = None;
    let mut messages = Vec::new();
    loop {
        let response = client.send_request(&ClientRequest::GetHistory {
            request_id: Uuid::new_v4(),
            with_user: with_user.clone(),
            before,
            limit: 50,
        })?;
        process_buffered_events(client, inbox)?;
        let Some(result) = successful_result(&response) else {
            print_response(&response);
            return Ok(());
        };
        let page: Vec<Message> = serde_json::from_value(result["messages"].clone())?;
        before = result["next_before"]
            .as_str()
            .map(Uuid::parse_str)
            .transpose()?;
        messages.extend(page);
        if before.is_none() {
            break;
        }
    }
    messages.reverse();
    for message in messages {
        let reply_context = message
            .reply_to
            .map(|message_id| format!("[reply to {message_id}] "))
            .unwrap_or_default();
        println!(
            "{} [{}] {} -> {}: {}{}",
            message.sent_at,
            message.message_id,
            message.sender_id,
            message.recipient_id,
            reply_context,
            message.body
        );
    }
    Ok(())
}

fn process_buffered_events(
    client: &mut MessagingClient,
    inbox: &mut MessageInbox,
) -> Result<(), Box<dyn std::error::Error>> {
    while let Some(frame) = client.take_event() {
        if let ServerFrame::Event { event, message, .. } = frame
            && event == "message_delivery"
        {
            let (is_new, response) = client.record_delivery_and_acknowledge(inbox, &message)?;
            if is_new {
                println!(
                    "Message {} from {}: {}",
                    message.message_id, message.sender_id, message.body
                );
            }
            print_response(&response);
        }
    }
    Ok(())
}

fn successful_result(frame: &ServerFrame) -> Option<&serde_json::Value> {
    match frame {
        ServerFrame::Response {
            ok: true,
            result: Some(result),
            ..
        } => Some(result),
        _ => None,
    }
}

fn response_succeeded(frame: &ServerFrame) -> bool {
    successful_result(frame).is_some()
}

fn print_response(frame: &ServerFrame) {
    match frame {
        ServerFrame::Response {
            ok: true,
            result: Some(result),
            ..
        } => println!("OK {result}"),
        ServerFrame::Response {
            ok: false,
            error: Some(error),
            ..
        } => println!("{}: {}", error.code.as_str(), error.message),
        _ => println!("Unexpected server frame."),
    }
}
