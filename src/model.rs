//! View state rebuilt from protocol events. The orchestrator stays the source of truth.

use crate::safety::strip_display;
use orchestre_protocol::{
    ContentBlock, Decision, Envelope, ErrorCode, Event, LiveEvent, PermissionAction, Scope,
    ServerMessage, SessionInfo, Status, ToolStatus, TurnEndReason, UsageSnapshot,
};

#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptItem {
    User {
        turn: u32,
        text: String,
    },
    Assistant {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        input: String,
        result: Option<String>,
        status: Option<ToolStatus>,
    },
    Diff {
        path: String,
        diff: String,
    },
    Note {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingPermission {
    pub request_id: String,
    pub action: PermissionAction,
    pub scopes: Vec<Scope>,
}

#[derive(Debug, Clone, Default)]
pub struct SessionView {
    pub session_id: Option<String>,
    pub workspace: String,
    pub trusted: bool,
    pub running: bool,
    pub last_seq: u64,
    pub items: Vec<TranscriptItem>,
    pub streaming: String,
    pub status: String,
    pub usage: UsageSnapshot,
    pub budget_warning: Option<String>,
    pub permission: Option<PendingPermission>,
    pub last_error: Option<String>,
    pub last_error_code: Option<ErrorCode>,
    pub welcomed: bool,
    pub sessions: Vec<SessionInfo>,
    pub last_turn: u32,
    pub ended: Option<TurnEndReason>,
}

impl SessionView {
    pub fn apply(&mut self, message: &ServerMessage) {
        match message {
            ServerMessage::Durable(envelope) => self.apply_durable(envelope),
            ServerMessage::Live(event) => self.apply_live(event),
        }
    }

    pub fn apply_durable(&mut self, envelope: &Envelope) {
        if envelope.seq <= self.last_seq && self.last_seq != 0 {
            return;
        }
        self.last_seq = envelope.seq;
        match &envelope.event {
            Event::SessionStarted(start) => {
                self.session_id = Some(start.session_id.clone());
                self.workspace = start.workspace.clone();
                self.trusted = start.trusted;
                self.usage.usd_limit = start.limits.session_usd;
                self.usage.model_turns_limit = start.limits.model_turns;
                self.usage.tool_calls_limit = start.limits.tool_calls;
                self.usage.context_limit = start.limits.context_tokens;
            }
            Event::SessionResumed(_) => {}
            Event::UserMessage(message) => {
                self.last_turn = message.turn;
                self.items.push(TranscriptItem::User {
                    turn: message.turn,
                    text: message.text.clone(),
                });
                for note in &message.notes {
                    self.items.push(TranscriptItem::Note { text: note.clone() });
                }
            }
            Event::ModelResponse(response) => {
                self.streaming.clear();
                let mut text = String::new();
                for block in &response.content {
                    if let ContentBlock::Text { text: piece } = block {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(piece);
                    }
                }
                if !text.is_empty() {
                    self.items.push(TranscriptItem::Assistant { text });
                }
            }
            Event::ModelFailed(failed) => {
                self.streaming.clear();
                self.items.push(TranscriptItem::Note {
                    text: format!(
                        "Model call failed ({}){}",
                        failed.class,
                        failed
                            .message
                            .as_deref()
                            .map(|m| format!(": {m}"))
                            .unwrap_or_default()
                    ),
                });
            }
            Event::ToolStarted(tool) => {
                self.items.push(TranscriptItem::Tool {
                    id: tool.tool_use_id.clone(),
                    name: tool.name.clone(),
                    input: tool.input.to_string(),
                    result: None,
                    status: None,
                });
            }
            Event::ToolResult(result) => {
                if let Some(TranscriptItem::Tool {
                    result: slot,
                    status,
                    ..
                }) = self.items.iter_mut().rev().find(|item| {
                    matches!(item, TranscriptItem::Tool { id, .. } if id == &result.tool_use_id)
                }) {
                    *slot = Some(result.text.clone());
                    *status = Some(result.status);
                }
            }
            Event::FileChanged(change) => {
                self.items.push(TranscriptItem::Diff {
                    path: change.path.clone(),
                    diff: change.diff.clone(),
                });
            }
            Event::TurnRejected(rejected) => {
                self.items.push(TranscriptItem::Note {
                    text: format!(
                        "Turn {} rejected. Restored: {}",
                        rejected.turn,
                        rejected.restored.join(", ")
                    ),
                });
            }
            Event::BudgetRaised(raised) => {
                self.items.push(TranscriptItem::Note {
                    text: format!(
                        "Raised {:?} from {} to {}",
                        raised.limit, raised.old, raised.new
                    ),
                });
            }
            Event::TurnEnded(ended) => {
                self.running = false;
                self.ended = Some(ended.reason);
                self.streaming.clear();
                let detail = ended
                    .detail
                    .as_deref()
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default();
                self.items.push(TranscriptItem::Note {
                    text: format!("Turn {} ended ({:?}){detail}", ended.turn, ended.reason),
                });
            }
            Event::PermissionRequest(request) => {
                self.permission = Some(PendingPermission {
                    request_id: request.request_id.clone(),
                    action: sanitize_action(&request.action),
                    scopes: request.scopes.clone(),
                });
            }
            Event::PermissionDecision(decision) => {
                if self
                    .permission
                    .as_ref()
                    .is_some_and(|pending| pending.request_id == decision.request_id)
                {
                    self.permission = None;
                }
                let word = match decision.decision {
                    Decision::Allow => "allowed",
                    Decision::Deny => "denied",
                };
                self.items.push(TranscriptItem::Note {
                    text: format!("Permission {word} ({})", decision.by),
                });
            }
            Event::Compacted(compacted) => {
                self.items.push(TranscriptItem::Note {
                    text: format!("History compacted: {}", compacted.summary),
                });
            }
            Event::GitStatus(_) | Event::GitFinished(_) => {}
            Event::ModelRequest(_) | Event::Unknown { .. } => {}
        }
    }

    pub fn apply_live(&mut self, event: &LiveEvent) {
        match event {
            LiveEvent::Welcome { sessions, .. } => {
                self.welcomed = true;
                self.sessions = sessions.clone();
            }
            LiveEvent::Sessions { sessions } => {
                self.sessions = sessions.clone();
            }
            LiveEvent::SessionAttached {
                session_id,
                workspace,
                trusted,
                last_seq,
                running,
            } => {
                self.session_id = Some(session_id.clone());
                self.workspace = workspace.clone();
                self.trusted = *trusted;
                self.running = *running;
                if *last_seq < self.last_seq {
                    self.last_seq = 0;
                    self.items.clear();
                }
            }
            LiveEvent::TextDelta { text, .. } => {
                self.streaming.push_str(text);
            }
            LiveEvent::Status { status } => {
                self.status = status_label(status);
                self.running = !matches!(status, Status::Idle);
            }
            LiveEvent::UsageSnapshot(usage) => {
                self.usage = usage.clone();
            }
            LiveEvent::BudgetWarning { limit, used, max } => {
                self.budget_warning = Some(format!("{limit:?} at {used:.2} of {max:.2}"));
            }
            LiveEvent::Error { code, message } => {
                self.last_error = Some(message.clone());
                self.last_error_code = Some(*code);
            }
            LiveEvent::Unknown { .. } => {}
        }
    }

    pub fn latest_diff(&self) -> Option<(&str, &str)> {
        self.items.iter().rev().find_map(|item| match item {
            TranscriptItem::Diff { path, diff } => Some((path.as_str(), diff.as_str())),
            _ => None,
        })
    }
}

fn sanitize_action(action: &PermissionAction) -> PermissionAction {
    PermissionAction {
        kind: action.kind,
        title: strip_display(&action.title),
        program: action.program.as_deref().map(strip_display),
        args: action.args.iter().map(|arg| strip_display(arg)).collect(),
        cwd: action.cwd.as_deref().map(strip_display),
        url: action.url.as_deref().map(strip_display),
        warnings: action
            .warnings
            .iter()
            .map(|warning| strip_display(warning))
            .collect(),
    }
}

fn status_label(status: &Status) -> String {
    match status {
        Status::Idle => "Idle".into(),
        Status::CallingModel => "Calling the model".into(),
        Status::RunningTool { name } => format!("Running {name}"),
        Status::WaitingRetry { seconds } => format!("Waiting {seconds:.0}s to retry"),
        Status::WaitingApproval { .. } => "Waiting for approval".into(),
    }
}

/// Rebuild a view from durable events alone, as a reconnecting client must.
pub fn replay_durable(events: &[Envelope]) -> SessionView {
    let mut view = SessionView::default();
    for event in events {
        view.apply_durable(event);
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchestre_protocol::{
        ContentBlock, Limits, ModelResponse, Price, ServerMessage, SessionStarted, Usage,
        UserMessage,
    };

    fn envelope(seq: u64, event: Event) -> Envelope {
        Envelope {
            v: 1,
            seq,
            ts: "2026-12-31T00:00:00.000Z".into(),
            event,
        }
    }

    fn start() -> SessionStarted {
        SessionStarted {
            session_id: "s1".into(),
            workspace: "project".into(),
            trusted: true,
            eval: false,
            app_version: "0".into(),
            provider: "fake".into(),
            model: "claude-sonnet-5-6".into(),
            effort: "medium".into(),
            max_tokens: 16,
            api_version: "2026-10-21".into(),
            price: Price {
                input: 2.0,
                output: 10.0,
                cache_write_5m: 2.5,
                cache_write_1h: 4.0,
                cache_read: 0.1,
                long_context: None,
                above_tokens: None,
                source: String::new(),
                date: String::new(),
            },
            limits: Limits {
                session_usd: 2.0,
                model_turns: 40,
                tool_calls: 100,
                wall_minutes: 30,
                context_tokens: 100_000,
                tool_result_tokens: 8000,
                read_file_bytes: 65536,
                instruction_bytes: 8192,
            },
            prefix_blob: "00".into(),
        }
    }

    #[test]
    fn durable_replay_matches_live_plus_durable_after_the_turn() {
        let events = vec![
            envelope(1, Event::SessionStarted(start())),
            envelope(
                2,
                Event::UserMessage(UserMessage {
                    turn: 1,
                    text: "hi".into(),
                    notes: vec![],
                }),
            ),
            envelope(
                3,
                Event::ModelResponse(ModelResponse {
                    call_id: "c1".into(),
                    message_id: "m1".into(),
                    request_id: None,
                    content: vec![ContentBlock::Text {
                        text: "hello".into(),
                    }],
                    stop_reason: "end_turn".into(),
                    usage: Usage::default(),
                    usd: 0.0,
                }),
            ),
        ];
        let durable_only = replay_durable(&events);
        let mut live = SessionView::default();
        live.apply(&ServerMessage::Live(LiveEvent::TextDelta {
            call_id: "c1".into(),
            block: 0,
            text: "hel".into(),
        }));
        for event in &events {
            live.apply(&ServerMessage::Durable(Box::new(event.clone())));
        }
        assert_eq!(durable_only.items, live.items);
        assert!(live.streaming.is_empty());
    }

    #[test]
    fn unknown_events_are_ignored() {
        let mut view = SessionView::default();
        view.apply(&ServerMessage::parse(r#"{"type":"confetti","data":{}}"#).unwrap());
        view.apply_durable(&envelope(
            1,
            Event::Unknown {
                kind: "from_the_future".into(),
                data: serde_json::json!({"x": 1}),
            },
        ));
        assert!(view.items.is_empty());
    }
}
