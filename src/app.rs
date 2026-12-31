use crate::term::Terminal;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use orchestre_gui::connect::{open, Connection};
use orchestre_gui::model::{SessionView, TranscriptItem};
use orchestre_gui::safety::{contains_remote_image, find_urls, strip_display};
use orchestre_gui::settings::{settings_path, ConnectChoice, Settings, ThemeChoice};
use orchestre_protocol::{Command, Decision, LimitKind, Overrides, Scope};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

actions!(
    orchestre,
    [
        Send,
        CancelTurn,
        RejectTurn,
        Palette,
        SettingsPane,
        ToggleTerminal,
        RaiseBudget
    ]
);

pub struct Gui {
    settings: Settings,
    connection: Option<Connection>,
    connection_label: String,
    view: SessionView,
    composer: Entity<TextareaState>,
    palette_query: Entity<TextareaState>,
    workspace_edit: Entity<TextareaState>,
    dirty: Arc<AtomicBool>,
    terminal: Option<Terminal>,
    term_lines: Vec<String>,
    show_terminal: bool,
    show_diff: bool,
    palette_open: bool,
    settings_open: bool,
    trust_prompt: bool,
    pending_url: Option<String>,
    permission_opened: Option<Instant>,
    allow_armed: bool,
    notice: Option<String>,
    focus: FocusHandle,
    term_focus: FocusHandle,
    deny_focus: FocusHandle,
}

impl Gui {
    pub fn new(demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load(&settings_path());
        apply_theme(settings.theme, window, cx);

        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message the agent")
                .auto_grow(2, 6)
                .submit_on_enter(true)
        });
        cx.subscribe_in(
            &composer,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    this.send_composer(state, window, cx);
                }
            },
        )
        .detach();

        let palette_query = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Command")
                .auto_grow(1, 1)
                .submit_on_enter(true)
        });
        let workspace_edit = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Workspace folder")
                .auto_grow(1, 2)
        });
        if !settings.workspace.is_empty() {
            workspace_edit.update(cx, |state, cx| {
                state.set_value(settings.workspace.clone(), window, cx);
            });
        }

        let mut gui = Self {
            settings,
            connection: None,
            connection_label: "disconnected".into(),
            view: SessionView::default(),
            composer,
            palette_query,
            workspace_edit,
            dirty: Arc::new(AtomicBool::new(false)),
            terminal: None,
            term_lines: Vec::new(),
            show_terminal: true,
            show_diff: true,
            palette_open: false,
            settings_open: false,
            trust_prompt: false,
            pending_url: None,
            permission_opened: None,
            allow_armed: false,
            notice: None,
            focus: cx.focus_handle(),
            term_focus: cx.focus_handle(),
            deny_focus: cx.focus_handle(),
        };
        gui.connect_now(cx);
        gui.start_terminal(window, cx);
        gui.pump(window, cx);
        #[cfg(windows)]
        crate::watchdog::start(window, gui.dirty.clone());
        if demo {
            gui.run_demo(window, cx);
        }
        gui
    }

    fn mark_dirty(&self, cx: &mut Context<Self>) {
        self.dirty.store(true, Ordering::Release);
        cx.notify();
    }

    fn connect_now(&mut self, cx: &mut Context<Self>) {
        match open(self.settings.connect) {
            Ok(connection) => {
                self.connection_label = connection.label.clone();
                self.connection = Some(connection);
                self.notice = None;
                if let Some(connection) = &self.connection {
                    let _ = connection.client.send(Command::ListSessions);
                }
            }
            Err(error) => {
                self.connection = None;
                self.connection_label = "disconnected".into();
                self.notice = Some(error);
            }
        }
        self.mark_dirty(cx);
    }

    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep = this.update_in(cx, |this, window, cx| {
                let mut changed = 0;
                if let Some(connection) = &this.connection {
                    changed = connection.client.drain(&mut this.view);
                }
                if this.view.last_error_code == Some(orchestre_protocol::ErrorCode::TrustRequired)
                    || this.view.last_error.as_deref() == Some("do you trust this folder?")
                {
                    this.trust_prompt = true;
                }
                if this.view.permission.is_some() && this.permission_opened.is_none() {
                    this.permission_opened = Some(Instant::now());
                    this.allow_armed = false;
                    this.deny_focus.focus(window, cx);
                }
                if this.view.permission.is_none() {
                    this.permission_opened = None;
                }
                if let Some(opened) = this.permission_opened {
                    this.allow_armed = opened.elapsed() >= Duration::from_millis(400);
                }
                if let Some(terminal) = &this.terminal {
                    let lines = terminal.lines();
                    if lines != this.term_lines {
                        this.term_lines = lines;
                        changed += 1;
                    }
                }
                if changed > 0 {
                    this.mark_dirty(cx);
                }
                let _ = window;
                true
            });
            if keep.is_err() {
                break;
            }
        })
        .detach();
    }

    fn start_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match Terminal::spawn(self.settings.terminal_scrollback) {
            Ok((terminal, mut wakeups)) => {
                self.term_lines = terminal.lines();
                self.terminal = Some(terminal);
                cx.spawn_in(window, async move |this, cx| {
                    use futures::StreamExt as _;
                    while wakeups.next().await.is_some() {
                        while wakeups.try_recv().is_ok() {}
                        let updated = this.update_in(cx, |this, _, cx| {
                            if let Some(terminal) = &this.terminal {
                                this.term_lines = terminal.lines();
                            }
                            this.mark_dirty(cx);
                        });
                        if updated.is_err() {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                })
                .detach();
            }
            Err(error) => {
                self.notice = Some(format!("terminal did not start: {error}"));
            }
        }
    }

    fn run_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_session(Some(true), cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                if let Some(connection) = &this.connection {
                    let _ = connection.client.send(Command::SendMessage {
                        text: "Show the fake turn".into(),
                    });
                }
                if let Some(terminal) = &this.terminal {
                    terminal.write("echo gui-terminal-ok\n");
                }
                this.mark_dirty(cx);
            });
        })
        .detach();
    }

    fn workspace(&self, cx: &App) -> String {
        let typed = self.workspace_edit.read(cx).value().to_string();
        if typed.trim().is_empty() {
            std::env::current_dir()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "project".into())
        } else {
            typed
        }
    }

    fn start_session(&mut self, trust: Option<bool>, cx: &mut Context<Self>) {
        let workspace = self.workspace(cx);
        self.settings.workspace = workspace.clone();
        let _ = self.settings.save(&settings_path());
        self.view.last_error = None;
        self.view.last_error_code = None;
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::StartSession {
                workspace,
                eval: false,
                overrides: Overrides::default(),
                trust,
            });
        }
        self.trust_prompt = false;
        self.mark_dirty(cx);
    }

    fn resume_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        if let Some(connection) = &self.connection {
            let _ = connection
                .client
                .send(Command::ResumeSession { session_id });
        }
        self.mark_dirty(cx);
    }

    fn send_composer(
        &mut self,
        state: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = state.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        if self.view.session_id.is_none() {
            self.start_session(None, cx);
        }
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::SendMessage { text });
        }
        state.update(cx, |state, cx| state.set_value("", window, cx));
        self.mark_dirty(cx);
    }

    fn transcript_rows(&self) -> Vec<TranscriptItem> {
        let mut rows = self.view.items.clone();
        if !self.view.streaming.is_empty() {
            rows.push(TranscriptItem::Assistant {
                text: self.view.streaming.clone(),
            });
        }
        rows
    }

    fn answer(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if decision == Decision::Allow && !self.allow_armed {
            return;
        }
        let Some(pending) = self.view.permission.clone() else {
            return;
        };
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::Answer {
                request_id: pending.request_id,
                decision,
                scope: Scope::Once,
            });
        }
        self.mark_dirty(cx);
    }

    fn run_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.palette_query.read(cx).value().to_ascii_lowercase();
        self.palette_open = false;
        if query.contains("setting") {
            self.settings_open = true;
        } else if query.contains("terminal") {
            self.show_terminal = !self.show_terminal;
        } else if query.contains("diff") {
            self.show_diff = !self.show_diff;
        } else if query.contains("dark") {
            self.settings.theme = ThemeChoice::Dark;
            apply_theme(ThemeChoice::Dark, window, cx);
        } else if query.contains("light") {
            self.settings.theme = ThemeChoice::Light;
            apply_theme(ThemeChoice::Light, window, cx);
        } else if query.contains("cancel") {
            self.cancel(cx);
        } else if query.contains("reject") {
            self.reject(cx);
        } else if query.contains("session") || query.contains("start") {
            self.start_session(None, cx);
        } else if query.contains("budget") {
            self.raise_budget(cx);
        } else if query.contains("connect") {
            self.connect_now(cx);
        }
        let _ = self.settings.save(&settings_path());
        self.mark_dirty(cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::Cancel);
        }
        self.mark_dirty(cx);
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        if self.view.last_turn == 0 {
            return;
        }
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::RejectTurn {
                turn: self.view.last_turn,
            });
        }
        self.mark_dirty(cx);
    }

    fn raise_budget(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = &self.connection {
            let _ = connection.client.send(Command::RaiseBudget {
                limit: LimitKind::SessionUsd,
                value: (self.view.usage.usd_limit * 2.0).max(1.0),
            });
            let _ = connection.client.send(Command::Continue);
        }
        self.mark_dirty(cx);
    }
}

fn apply_theme(choice: ThemeChoice, window: &mut Window, cx: &mut App) {
    match choice {
        ThemeChoice::System => {
            gpui_kit::component::Theme::sync_system_appearance(Some(window), cx);
        }
        ThemeChoice::Light => {
            gpui_kit::component::Theme::change(
                gpui_kit::component::ThemeMode::Light,
                Some(window),
                cx,
            );
        }
        ThemeChoice::Dark => {
            gpui_kit::component::Theme::change(
                gpui_kit::component::ThemeMode::Dark,
                Some(window),
                cx,
            );
        }
    }
}

impl Focusable for Gui {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Gui {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.dirty.store(false, Ordering::Release);
        let usage = &self.view.usage;
        let cache = usage
            .cache_read_share
            .map(|share| format!("{:.0}% cache", share * 100.0))
            .unwrap_or_else(|| "cache —".into());
        let mut budget = format!(
            "${:.4} / ${:.2}   turns {}/{}   tools {}/{}   context {}/{}   {cache}",
            usage.usd,
            usage.usd_limit,
            usage.model_turns,
            usage.model_turns_limit,
            usage.tool_calls,
            usage.tool_calls_limit,
            usage.context_tokens,
            usage.context_limit
        );
        if let Some(warning) = &self.view.budget_warning {
            budget.push_str("   ");
            budget.push_str(warning);
        }

        let sessions = v_flex()
            .id("sessions")
            .role(Role::List)
            .aria_label("Sessions")
            .w(px(220.))
            .h_full()
            .p_2()
            .gap_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .child("Sessions")
            .child(
                Button::new("start")
                    .label("New session")
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.start_session(None, cx))),
            )
            .children(self.view.sessions.iter().map(|session| {
                let session_id = session.session_id.clone();
                div()
                    .id(session.session_id.clone())
                    .role(Role::ListItem)
                    .aria_label(session.title.clone())
                    .p_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resume_session(session_id.clone(), cx);
                    }))
                    .child(format!("{}  ${:.3}", session.title, session.usd))
            }))
            .child(
                div()
                    .text_size(px(12.))
                    .child(self.connection_label.clone()),
            )
            .child(div().text_size(px(12.)).child(if self.view.trusted {
                "Folder trusted"
            } else {
                "Folder not trusted"
            }));

        let transcript = v_flex()
            .id("transcript-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(
                self.transcript_rows()
                    .into_iter()
                    .map(|item| render_item(item, cx)),
            );

        let right = v_flex()
            .w(px(360.))
            .h_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .when(self.show_diff, |this| {
                this.child(
                    v_flex()
                        .id("diff")
                        .flex_1()
                        .min_h_0()
                        .p_2()
                        .child("Diff")
                        .child(
                            div()
                                .id("diff-body")
                                .font_family("Consolas")
                                .text_size(px(12.))
                                .whitespace_nowrap()
                                .child(match self.view.latest_diff() {
                                    Some((path, diff)) => {
                                        format!("{}\n{}", strip_display(path), strip_display(diff))
                                    }
                                    None => "No file change yet.".into(),
                                }),
                        )
                        .child(
                            Button::new("reject-patch")
                                .label("Reject this patch")
                                .on_click(cx.listener(|this, _, _, cx| this.reject(cx))),
                        ),
                )
            })
            .when(self.show_terminal, |this| {
                this.child(
                    v_flex()
                        .id("terminal")
                        .role(Role::Group)
                        .aria_label("Terminal. Click, then type. OSC 52 clipboard is denied.")
                        .tab_index(0)
                        .track_focus(&self.term_focus)
                        .h(px(280.))
                        .p_2()
                        .font_family("Consolas")
                        .text_size(px(12.))
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.term_focus, cx);
                        }))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if let Some(bytes) = terminal_bytes(event) {
                                if let Some(terminal) = &this.terminal {
                                    terminal.write_bytes(&bytes);
                                }
                            }
                            cx.stop_propagation();
                        }))
                        .child("Terminal")
                        .children(self.term_lines.iter().map(|line| {
                            div()
                                .h(px(15.))
                                .whitespace_nowrap()
                                .child(strip_display(line))
                        })),
                )
            });

        v_flex()
            .id("orchestre")
            .track_focus(&self.focus)
            .key_context("Orchestre")
            .on_action(cx.listener(|this, _: &Palette, window, cx| {
                this.palette_open = true;
                this.palette_query
                    .update(cx, |state, cx| state.focus(window, cx));
                this.mark_dirty(cx);
            }))
            .on_action(cx.listener(|this, _: &SettingsPane, _, cx| {
                this.settings_open = true;
                this.mark_dirty(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, _, cx| {
                this.show_terminal = !this.show_terminal;
                this.mark_dirty(cx);
            }))
            .on_action(cx.listener(|this, _: &CancelTurn, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &RejectTurn, _, cx| this.reject(cx)))
            .on_action(cx.listener(|this, _: &RaiseBudget, _, cx| this.raise_budget(cx)))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(self.settings.font_px))
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child("Orchestre")
                    .child(div().flex_1().child(budget))
                    .child(self.view.status.clone())
                    .child(
                        Button::new("cancel")
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("reject")
                            .label("Reject turn")
                            .on_click(cx.listener(|this, _, _, cx| this.reject(cx))),
                    )
                    .child(
                        Button::new("budget")
                            .label("Raise budget")
                            .on_click(cx.listener(|this, _, _, cx| this.raise_budget(cx))),
                    )
                    .child(
                        Button::new("palette-btn")
                            .label("Commands")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.palette_open = true;
                                this.palette_query
                                    .update(cx, |state, cx| state.focus(window, cx));
                                this.mark_dirty(cx);
                            })),
                    )
                    .child(
                        Button::new("settings-btn")
                            .label("Settings")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_open = true;
                                this.mark_dirty(cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(sessions)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("transcript")
                                    .role(Role::List)
                                    .aria_label("Transcript")
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .h_full()
                                    .overflow_hidden()
                                    .child(transcript),
                            )
                            .child(
                                h_flex()
                                    .p_2()
                                    .gap_2()
                                    .child(div().flex_1().child(Textarea::new(&self.composer)))
                                    .child(Button::new("send").label("Send").primary().on_click(
                                        cx.listener(|this, _, window, cx| {
                                            let state = this.composer.clone();
                                            this.send_composer(&state, window, cx);
                                        }),
                                    )),
                            ),
                    )
                    .child(right),
            )
            .when_some(self.notice.clone(), |this, notice| {
                this.child(div().p_2().child(notice))
            })
            .when(self.trust_prompt, |this| {
                this.child(dimmer(self.render_trust(cx)))
            })
            .when(self.view.permission.is_some(), |this| {
                this.child(dimmer(self.render_permission(cx)))
            })
            .when(self.palette_open, |this| {
                this.child(dimmer(self.render_palette(cx)))
            })
            .when(self.settings_open, |this| {
                this.child(dimmer(self.render_settings(cx)))
            })
            .when(self.pending_url.is_some(), |this| {
                this.child(dimmer(self.render_link(cx)))
            })
    }
}

impl Gui {
    fn render_trust(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        overlay(
            "Trust this folder?",
            "A trusted folder may load repo instructions. An untrusted folder stays closed.",
            cx,
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("trust-no")
                        .label("Do not trust")
                        .primary()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.start_session(Some(false), cx)),
                        ),
                )
                .child(
                    Button::new("trust-yes")
                        .label("Trust")
                        .on_click(cx.listener(|this, _, _, cx| this.start_session(Some(true), cx))),
                ),
        )
    }

    fn render_permission(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.view.permission.clone().unwrap();
        let action = pending.action;
        let mut body = format!(
            "{}\nprogram: {}\nargs: {}\ncwd: {}",
            strip_display(&action.title),
            action.program.clone().unwrap_or_default(),
            action.args.join(" "),
            action.cwd.clone().unwrap_or_default()
        );
        if let Some(url) = &action.url {
            body.push_str(&format!("\nurl: {url}"));
        }
        for warning in &action.warnings {
            body.push('\n');
            body.push_str(warning);
        }
        if matches!(action.kind, orchestre_protocol::ActionKind::NetworkShell) {
            body.push_str(
                "\nA network command can send out anything it can read. There is no session-wide allow.",
            );
        }
        overlay("Permission request", &body, cx)
            .track_focus(&self.deny_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    this.answer(Decision::Deny, cx);
                }
            }))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("deny").label("Deny").primary().on_click(
                            cx.listener(|this, _, _, cx| this.answer(Decision::Deny, cx)),
                        ),
                    )
                    .child(
                        Button::new("allow").label("Allow once").on_click(
                            cx.listener(|this, _, _, cx| this.answer(Decision::Allow, cx)),
                        ),
                    ),
            )
    }

    fn render_palette(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        overlay(
            "Command palette",
            "start session, cancel, reject, raise budget, terminal, diff, settings, dark, light, connect",
            cx,
        )
        .child(Textarea::new(&self.palette_query))
        .child(
            Button::new("palette-run")
                .label("Run")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.run_palette(window, cx))),
        )
        .child(
            Button::new("palette-close")
                .label("Close")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.palette_open = false;
                    this.mark_dirty(cx);
                })),
        )
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        overlay("Settings", "Theme, connection, and workspace.", cx)
            .child(Textarea::new(&self.workspace_edit))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("theme-system")
                            .label("System")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.theme = ThemeChoice::System;
                                apply_theme(ThemeChoice::System, window, cx);
                                let _ = this.settings.save(&settings_path());
                                this.mark_dirty(cx);
                            })),
                    )
                    .child(
                        Button::new("theme-light")
                            .label("Light")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.theme = ThemeChoice::Light;
                                apply_theme(ThemeChoice::Light, window, cx);
                                let _ = this.settings.save(&settings_path());
                                this.mark_dirty(cx);
                            })),
                    )
                    .child(
                        Button::new("theme-dark")
                            .label("Dark")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.theme = ThemeChoice::Dark;
                                apply_theme(ThemeChoice::Dark, window, cx);
                                let _ = this.settings.save(&settings_path());
                                this.mark_dirty(cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("conn-auto").label("Auto").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.settings.connect = ConnectChoice::Auto;
                            let _ = this.settings.save(&settings_path());
                            this.connect_now(cx);
                        },
                    )))
                    .child(
                        Button::new("conn-fake")
                            .label("Fake server")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.connect = ConnectChoice::Fake;
                                let _ = this.settings.save(&settings_path());
                                this.connect_now(cx);
                            })),
                    )
                    .child(
                        Button::new("conn-pipe")
                            .label("Orchestrator pipe")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.connect = ConnectChoice::Pipe;
                                let _ = this.settings.save(&settings_path());
                                this.connect_now(cx);
                            })),
                    ),
            )
            .child(
                Button::new("settings-close")
                    .label("Close")
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.workspace = this.workspace(cx);
                        let _ = this.settings.save(&settings_path());
                        this.settings_open = false;
                        this.mark_dirty(cx);
                    })),
            )
    }

    fn render_link(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let url = self.pending_url.clone().unwrap_or_default();
        overlay(
            "Open this link?",
            &format!("The real address is:\n{url}"),
            cx,
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("link-no")
                        .label("Cancel")
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending_url = None;
                            this.mark_dirty(cx);
                        })),
                )
                .child(Button::new("link-yes").label("Open").on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(url) = this.pending_url.take() {
                            let _ = open_url(&url);
                        }
                        this.mark_dirty(cx);
                    },
                ))),
        )
    }
}

fn overlay(title: &str, body: &str, cx: &mut Context<Gui>) -> Stateful<Div> {
    v_flex()
        .id(title.to_string())
        .role(Role::AlertDialog)
        .aria_label(title.to_string())
        .gap_3()
        .p_4()
        .w(px(520.))
        .rounded_lg()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .child(title.to_string())
        .child(body.to_string())
}

fn dimmer(card: impl IntoElement) -> gpui_kit::Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.5))
        .child(card)
}

fn shown(text: &str) -> String {
    let mut text = strip_display(text);
    if contains_remote_image(&text) {
        text = text.replace("![", "[remote image blocked]![");
    }
    text
}

fn terminal_bytes(event: &KeyDownEvent) -> Option<Vec<u8>> {
    let stroke = &event.keystroke;
    if stroke.modifiers.control && stroke.key == "c" {
        return Some(vec![0x03]);
    }
    if stroke.modifiers.control || stroke.modifiers.platform {
        return None;
    }
    match stroke.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(vec![0x7f]),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(vec![0x1b]),
        "up" => Some(b"\x1b[A".to_vec()),
        "down" => Some(b"\x1b[B".to_vec()),
        "right" => Some(b"\x1b[C".to_vec()),
        "left" => Some(b"\x1b[D".to_vec()),
        _ => stroke
            .key_char
            .as_ref()
            .map(|text| text.as_bytes().to_vec()),
    }
}

fn render_item(item: TranscriptItem, cx: &mut Context<Gui>) -> AnyElement {
    match item {
        TranscriptItem::User { turn, text } => {
            let text = shown(&text);
            div()
                .id(("user", turn as usize))
                .role(Role::ListItem)
                .aria_label(text.clone())
                .w_full()
                .p_2()
                .child(format!("You: {text}"))
                .into_any_element()
        }
        TranscriptItem::Assistant { text } => {
            let text = shown(&text);
            let urls = find_urls(&text);
            let label = text.clone();
            div()
                .id(SharedString::from(format!("asst-{}", label.len())))
                .role(Role::ListItem)
                .aria_label(label.clone())
                .w_full()
                .p_2()
                .child(label)
                .when(!urls.is_empty(), |this| {
                    this.child(
                        Button::new(SharedString::from(format!("link-{}", urls[0])))
                            .label("Open link…")
                            .on_click(cx.listener({
                                let url = urls[0].clone();
                                move |this, _, _, cx| {
                                    this.pending_url = Some(url.clone());
                                    this.mark_dirty(cx);
                                }
                            })),
                    )
                })
                .into_any_element()
        }
        TranscriptItem::Tool {
            name,
            input,
            result,
            status,
            ..
        } => div()
            .w_full()
            .p_2()
            .border_1()
            .border_color(cx.theme().border)
            .child(format!(
                "Tool {} {status:?}\n{}\n{}",
                shown(&name),
                shown(&input),
                shown(&result.unwrap_or_default())
            ))
            .into_any_element(),
        TranscriptItem::Diff { path, diff } => div()
            .w_full()
            .p_2()
            .font_family("Consolas")
            .child(format!("{}\n{}", shown(&path), shown(&diff)))
            .into_any_element(),
        TranscriptItem::Note { text } => {
            div().w_full().p_2().child(shown(&text)).into_any_element()
        }
    }
}

fn open_url(url: &str) -> std::io::Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Ok(());
    }
    if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}
