//! A local stand-in for the orchestrator. It speaks the vendored protocol and never calls a model.

use crate::frames::{read_command, write_server};
use orchestre_protocol::{
    ActionKind, Command, ContentBlock, Decision, Envelope, ErrorCode, Event, FileChange, Limits,
    LiveEvent, ModelResponse, PermissionAction, PermissionDecision, PermissionRequest, Price,
    Scope, ServerMessage, SessionInfo, SessionStarted, Status, ToolResult, ToolStarted, ToolStatus,
    TurnEndReason, TurnEnded, Usage, UsageSnapshot, UserMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR,
};
use std::io::{BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn serve(listener: TcpListener, stop: Arc<AtomicBool>) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                thread::spawn(move || {
                    let _ = handle_client(stream);
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(std::time::Duration::from_millis(30));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn spawn_background(addr: &str) -> std::io::Result<(String, Arc<AtomicBool>)> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?.to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::spawn(move || {
        let _ = serve(listener, flag);
    });
    Ok((bound, stop))
}

struct Session {
    id: String,
    workspace: String,
    trusted: bool,
    seq: u64,
    turn: u32,
    running: bool,
    pending: Option<String>,
    usd: f64,
}

impl Session {
    fn envelope(&mut self, event: Event) -> ServerMessage {
        self.seq += 1;
        ServerMessage::Durable(Box::new(Envelope {
            v: 1,
            seq: self.seq,
            ts: now_ts(),
            event,
        }))
    }
}

fn handle_client(stream: TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    let mut session: Option<Session> = None;
    let mut greeted = false;

    while let Some(command) = read_command(&mut reader).map_err(io_other)? {
        if !greeted {
            match command {
                Command::Hello {
                    major,
                    minor: _,
                    client: _,
                } => {
                    if major != PROTOCOL_MAJOR {
                        send(
                            &mut writer,
                            &ServerMessage::Live(LiveEvent::Error {
                                code: ErrorCode::VersionMismatch,
                                message: format!(
                                    "client protocol {major}, server {PROTOCOL_MAJOR}"
                                ),
                            }),
                        )?;
                        return Ok(());
                    }
                    greeted = true;
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::Welcome {
                            major: PROTOCOL_MAJOR,
                            minor: PROTOCOL_MINOR,
                            sessions: vec![],
                        }),
                    )?;
                }
                _ => {
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::Error {
                            code: ErrorCode::BadRequest,
                            message: "hello first".into(),
                        }),
                    )?;
                }
            }
            continue;
        }

        match command {
            Command::Hello { .. } => {}
            Command::ListSessions => {
                send(
                    &mut writer,
                    &ServerMessage::Live(LiveEvent::Sessions {
                        sessions: session.as_ref().map(session_info).into_iter().collect(),
                    }),
                )?;
            }
            Command::StartSession {
                workspace,
                eval: _,
                overrides: _,
                trust,
            } => {
                if trust.is_none() {
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::Error {
                            code: ErrorCode::TrustRequired,
                            message: "do you trust this folder?".into(),
                        }),
                    )?;
                    continue;
                }
                let trusted = trust.unwrap_or(false);
                let mut next = Session {
                    id: format!("fake-{}", now_ts().replace([':', '.'], "")),
                    workspace: workspace.clone(),
                    trusted,
                    seq: 0,
                    turn: 0,
                    running: false,
                    pending: None,
                    usd: 0.0,
                };
                send(
                    &mut writer,
                    &ServerMessage::Live(LiveEvent::SessionAttached {
                        session_id: next.id.clone(),
                        workspace: workspace.clone(),
                        trusted,
                        last_seq: 0,
                        running: false,
                    }),
                )?;
                let started = next.envelope(Event::SessionStarted(SessionStarted {
                    session_id: next.id.clone(),
                    workspace,
                    trusted,
                    eval: false,
                    app_version: "fake".into(),
                    provider: "fake".into(),
                    model: "claude-sonnet-5-6".into(),
                    effort: "medium".into(),
                    max_tokens: 16_000,
                    api_version: "2026-10-21".into(),
                    price: price(),
                    limits: limits(),
                    prefix_blob: "00".into(),
                }));
                send(&mut writer, &started)?;
                send_status(&mut writer, Status::Idle)?;
                send_usage(&mut writer, &next)?;
                send(
                    &mut writer,
                    &ServerMessage::Live(LiveEvent::Sessions {
                        sessions: vec![session_info(&next)],
                    }),
                )?;
                session = Some(next);
            }
            Command::ResumeSession { session_id }
            | Command::Attach {
                session_id,
                after_seq: _,
            } => {
                if let Some(current) = session.as_ref().filter(|s| s.id == session_id) {
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::SessionAttached {
                            session_id: current.id.clone(),
                            workspace: current.workspace.clone(),
                            trusted: current.trusted,
                            last_seq: current.seq,
                            running: current.running,
                        }),
                    )?;
                } else {
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::Error {
                            code: ErrorCode::UnknownSession,
                            message: session_id,
                        }),
                    )?;
                }
            }
            Command::DeleteSession { session_id: _ } => {
                session = None;
                send(
                    &mut writer,
                    &ServerMessage::Live(LiveEvent::Sessions { sessions: vec![] }),
                )?;
            }
            Command::SendMessage { text } => {
                let Some(current) = session.as_mut() else {
                    send_error(&mut writer, ErrorCode::BadRequest, "no session")?;
                    continue;
                };
                if current.running {
                    send_error(&mut writer, ErrorCode::Busy, "a turn is running")?;
                    continue;
                }
                current.running = true;
                current.turn += 1;
                let turn = current.turn;
                let user = current.envelope(Event::UserMessage(UserMessage {
                    turn,
                    text: text.clone(),
                    notes: vec![],
                }));
                send(&mut writer, &user)?;
                send_status(&mut writer, Status::CallingModel)?;
                for piece in ["Looking", " at", " the", " project."] {
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::TextDelta {
                            call_id: format!("call-{turn}"),
                            block: 0,
                            text: piece.into(),
                        }),
                    )?;
                }
                let response = current.envelope(Event::ModelResponse(ModelResponse {
                    call_id: format!("call-{turn}"),
                    message_id: format!("msg-{turn}"),
                    request_id: None,
                    content: vec![ContentBlock::Text {
                        text: format!("Looking at the project. You asked: {text}"),
                    }],
                    stop_reason: "tool_use".into(),
                    usage: Usage {
                        input: 120,
                        output: 24,
                        ..Usage::default()
                    },
                    usd: 0.001,
                }));
                send(&mut writer, &response)?;
                current.usd += 0.001;
                send_status(
                    &mut writer,
                    Status::RunningTool {
                        name: "read".into(),
                    },
                )?;
                let tool_id = format!("tool-{turn}");
                let started = current.envelope(Event::ToolStarted(ToolStarted {
                    tool_use_id: tool_id.clone(),
                    name: "read".into(),
                    input: serde_json::json!({"path": "README.md"}),
                    side_effects: false,
                }));
                send(&mut writer, &started)?;
                let result = current.envelope(Event::ToolResult(ToolResult {
                    tool_use_id: tool_id.clone(),
                    status: ToolStatus::Ok,
                    text: "README.md (lines 1-2 of 2)\n1|# Orchestre GUI\n2|Fake session.".into(),
                    full_output_blob: None,
                    duration_ms: 4,
                }));
                send(&mut writer, &result)?;
                let change = current.envelope(Event::FileChanged(FileChange {
                    turn,
                    tool_use_id: tool_id,
                    path: "notes.txt".into(),
                    pre_image: None,
                    hash_after: "11".into(),
                    diff_blob: "22".into(),
                    diff: "--- /dev/null\n+++ b/notes.txt\n@@ -0,0 +1 @@\n+fake change\n".into(),
                    created_dirs: vec![],
                }));
                send(&mut writer, &change)?;
                let request_id = format!("perm-{turn}");
                current.pending = Some(request_id.clone());
                let permission = current.envelope(Event::PermissionRequest(PermissionRequest {
                    request_id: request_id.clone(),
                    turn,
                    tool_use_id: format!("shell-{turn}"),
                    action: PermissionAction {
                        kind: ActionKind::Shell,
                        title: "Run cargo test".into(),
                        program: Some("cargo".into()),
                        args: vec!["test".into()],
                        cwd: Some(current.workspace.clone()),
                        url: None,
                        warnings: vec!["This command runs with your normal user rights only after you allow it.".into()],
                    },
                    hash: "33".into(),
                    scopes: vec![Scope::Once],
                }));
                send(&mut writer, &permission)?;
                send_status(&mut writer, Status::WaitingApproval { request_id })?;
                send_usage(&mut writer, current)?;
            }
            Command::Answer {
                request_id,
                decision,
                scope,
            } => {
                let Some(current) = session.as_mut() else {
                    send_error(&mut writer, ErrorCode::BadRequest, "no session")?;
                    continue;
                };
                if current.pending.as_deref() != Some(request_id.as_str()) {
                    send_error(&mut writer, ErrorCode::AlreadyDecided, "already decided")?;
                    continue;
                }
                current.pending = None;
                let recorded = current.envelope(Event::PermissionDecision(PermissionDecision {
                    request_id,
                    decision,
                    scope,
                    by: "user".into(),
                }));
                send(&mut writer, &recorded)?;
                let turn = current.turn;
                let closing = match decision {
                    Decision::Allow => "The fake command was allowed. Nothing was executed.",
                    Decision::Deny => "The fake command was denied.",
                };
                let response = current.envelope(Event::ModelResponse(ModelResponse {
                    call_id: format!("call-{turn}-b"),
                    message_id: format!("msg-{turn}-b"),
                    request_id: None,
                    content: vec![ContentBlock::Text {
                        text: closing.into(),
                    }],
                    stop_reason: "end_turn".into(),
                    usage: Usage {
                        input: 80,
                        cache_read: 100,
                        output: 12,
                        ..Usage::default()
                    },
                    usd: 0.0004,
                }));
                send(&mut writer, &response)?;
                current.usd += 0.0004;
                let ended = current.envelope(Event::TurnEnded(TurnEnded {
                    turn,
                    reason: TurnEndReason::Done,
                    detail: None,
                }));
                send(&mut writer, &ended)?;
                current.running = false;
                send_status(&mut writer, Status::Idle)?;
                send_usage(&mut writer, current)?;
                send(
                    &mut writer,
                    &ServerMessage::Live(LiveEvent::Sessions {
                        sessions: vec![session_info(current)],
                    }),
                )?;
            }
            Command::Cancel => {
                if let Some(current) = session.as_mut() {
                    if current.running {
                        let turn = current.turn;
                        current.pending = None;
                        current.running = false;
                        let ended = current.envelope(Event::TurnEnded(TurnEnded {
                            turn,
                            reason: TurnEndReason::Cancelled,
                            detail: Some("cancelled from the GUI".into()),
                        }));
                        send(&mut writer, &ended)?;
                        send_status(&mut writer, Status::Idle)?;
                    }
                }
            }
            Command::RejectTurn { turn } => {
                if let Some(current) = session.as_mut() {
                    let rejected =
                        current.envelope(Event::TurnRejected(orchestre_protocol::TurnRejected {
                            turn,
                            restored: vec!["notes.txt".into()],
                            left_alone: vec![],
                        }));
                    send(&mut writer, &rejected)?;
                }
            }
            Command::RaiseBudget { limit, value } => {
                if let Some(current) = session.as_mut() {
                    let raised =
                        current.envelope(Event::BudgetRaised(orchestre_protocol::BudgetRaised {
                            limit,
                            old: current.usd,
                            new: value,
                        }));
                    send(&mut writer, &raised)?;
                    send(
                        &mut writer,
                        &ServerMessage::Live(LiveEvent::BudgetWarning {
                            limit,
                            used: current.usd,
                            max: value,
                        }),
                    )?;
                }
            }
            Command::Continue => {
                send_status(&mut writer, Status::Idle)?;
            }
            // The fake server has no repository. A newer client may still send this command.
            Command::GitAction { .. } => {
                send_error(
                    &mut writer,
                    ErrorCode::BadRequest,
                    "git_action is not available",
                )?;
            }
        }
    }
    Ok(())
}

fn session_info(session: &Session) -> SessionInfo {
    SessionInfo {
        session_id: session.id.clone(),
        workspace: session.workspace.clone(),
        started: now_ts(),
        running: session.running,
        turns: session.turn,
        usd: session.usd,
        title: "Fake session".into(),
    }
}

fn send(writer: &mut impl Write, message: &ServerMessage) -> std::io::Result<()> {
    write_server(writer, message).map_err(io_other)
}

fn send_error(writer: &mut impl Write, code: ErrorCode, message: &str) -> std::io::Result<()> {
    send(
        writer,
        &ServerMessage::Live(LiveEvent::Error {
            code,
            message: message.into(),
        }),
    )
}

fn send_status(writer: &mut impl Write, status: Status) -> std::io::Result<()> {
    send(writer, &ServerMessage::Live(LiveEvent::Status { status }))
}

fn send_usage(writer: &mut impl Write, session: &Session) -> std::io::Result<()> {
    send(
        writer,
        &ServerMessage::Live(LiveEvent::UsageSnapshot(UsageSnapshot {
            input: 200,
            cache_read: 100,
            output: 36,
            usd: session.usd,
            cache_read_share: Some(0.5),
            context_tokens: 400,
            context_limit: 100_000,
            usd_limit: 2.0,
            model_turns: session.turn as u64,
            model_turns_limit: 40,
            tool_calls: session.turn as u64,
            tool_calls_limit: 100,
            ..UsageSnapshot::default()
        })),
    )
}

fn price() -> Price {
    Price {
        input: 2.0,
        output: 10.0,
        cache_write_5m: 2.5,
        cache_write_1h: 4.0,
        cache_read: 0.1,
        long_context: None,
        above_tokens: None,
        source: "built-in".into(),
        date: "2026-12-30".into(),
    }
}

fn limits() -> Limits {
    Limits {
        session_usd: 2.0,
        model_turns: 40,
        tool_calls: 100,
        wall_minutes: 30,
        context_tokens: 100_000,
        tool_result_tokens: 8000,
        read_file_bytes: 65536,
        instruction_bytes: 8192,
    }
}

fn now_ts() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{millis}")
}

fn io_other(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(error.to_string())
}
