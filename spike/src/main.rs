#![cfg_attr(windows, windows_subsystem = "windows")]

mod term;
#[cfg(windows)]
mod watchdog;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LOG_ROWS: usize = 100_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scenario {
    Idle,
    Stream,
    LogScroll,
    Terminal,
    Dialog,
}

#[derive(Clone)]
struct Args {
    scenario: Scenario,
    seconds: Option<u64>,
    out: Option<String>,
    events: Option<String>,
    watchdog: bool,
    messages: usize,
}

fn parse_args() -> Args {
    let mut args = Args {
        scenario: Scenario::Idle,
        seconds: None,
        out: None,
        events: None,
        watchdog: false,
        messages: 50_000,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--scenario" => {
                args.scenario = match it.next().as_deref() {
                    Some("stream") => Scenario::Stream,
                    Some("logscroll") => Scenario::LogScroll,
                    Some("terminal") => Scenario::Terminal,
                    Some("dialog") => Scenario::Dialog,
                    _ => Scenario::Idle,
                }
            }
            "--seconds" => args.seconds = it.next().and_then(|s| s.parse().ok()),
            "--out" => args.out = it.next(),
            "--events" => args.events = it.next(),
            "--watchdog" => args.watchdog = true,
            "--messages" => {
                args.messages = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(args.messages)
                    .max(1)
            }
            _ => {}
        }
    }
    args
}

struct Events(Option<std::fs::File>);

impl Events {
    fn log(&mut self, value: serde_json::Value) {
        if let Some(file) = self.0.as_mut() {
            let _ = writeln!(file, "{value}");
            let _ = file.flush();
        }
    }
}

struct Spike {
    args: Args,
    started: Instant,
    spawned_at_ms: Option<u128>,
    events: Events,
    messages: Vec<SharedString>,
    transcript: ListState,
    log: UniformListScrollHandle,
    log_pos: usize,
    composer: Entity<TextareaState>,
    terminal: Option<term::Terminal>,
    term_lines: Vec<SharedString>,
    dialog_open: bool,
    decision: Option<&'static str>,
    dirty: Arc<AtomicBool>,
    frames: Vec<f64>,
    last_frame: Option<Instant>,
    renders: u64,
    direction: f32,
}

fn message_text(ix: usize) -> SharedString {
    let words = [
        "tokens",
        "cache",
        "prefix",
        "patch",
        "日本語",
        "한글",
        "العربية",
        "עברית",
        "office",
        "👨‍👩‍👧‍👦",
    ];
    let lines = 1 + ix % 5;
    let mut text = format!("Message {ix}: ");
    for i in 0..lines * 12 {
        text.push_str(words[(ix + i * 7) % words.len()]);
        text.push(' ');
    }
    text.into()
}

impl Spike {
    fn new(args: Args, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
                    let text = state.read(cx).value().to_string();
                    this.events
                        .log(serde_json::json!({"event": "submit", "text": text}));
                    state.update(cx, |state, cx| state.set_value("", window, cx));
                }
                if let InputEvent::Change = event {
                    let text = state.read(cx).value().to_string();
                    this.events
                        .log(serde_json::json!({"event": "change", "text": text}));
                }
            },
        )
        .detach();

        let messages: Vec<SharedString> = (0..args.messages).map(message_text).collect();
        let transcript = ListState::new(args.messages, ListAlignment::Bottom, px(200.));
        transcript.set_follow_mode(FollowMode::Tail);

        let events_file = args.events.as_ref().and_then(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
        });

        let mut spike = Self {
            started: Instant::now(),
            spawned_at_ms: std::env::var("SPIKE_SPAWNED_AT_MS")
                .ok()
                .and_then(|s| s.parse().ok()),
            events: Events(events_file),
            messages,
            transcript,
            log: UniformListScrollHandle::new(),
            log_pos: 0,
            composer,
            terminal: None,
            term_lines: Vec::new(),
            dialog_open: args.scenario == Scenario::Dialog,
            decision: None,
            dirty: Arc::new(AtomicBool::new(false)),
            frames: Vec::new(),
            last_frame: None,
            renders: 0,
            direction: -1.0,
            args,
        };
        spike.start(window, cx);
        spike
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if self.args.watchdog {
            watchdog::start(window, self.dirty.clone());
        }
        if let Some(seconds) = self.args.seconds {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(seconds))
                    .await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.finish();
                    cx.quit();
                });
            })
            .detach();
        }
        match self.args.scenario {
            Scenario::Stream => {
                self.stream_tokens(cx);
                self.drive(window, cx);
            }
            Scenario::LogScroll => self.drive(window, cx),
            Scenario::Terminal => self.start_terminal(window, cx),
            Scenario::Dialog | Scenario::Idle => {}
        }
        if self.args.scenario != Scenario::Dialog {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        }
    }

    fn mark_dirty(&self, cx: &mut Context<Self>) {
        self.dirty.store(true, Ordering::Release);
        cx.notify();
    }

    fn stream_tokens(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut n = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                n += 1;
                let updated = this.update(cx, |this, cx| {
                    let ix = this.messages.len() - 1;
                    let mut text = this.messages[ix].to_string();
                    text.push_str(if n % 17 == 0 { "\n" } else { " token" });
                    if text.len() > 4000 {
                        text = "Streaming:".into();
                    }
                    this.messages[ix] = text.into();
                    this.transcript.remeasure_items(ix..ix + 1);
                    this.mark_dirty(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn drive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, |this, window, cx| {
            let now = Instant::now();
            if let Some(last) = this.last_frame.replace(now) {
                this.frames.push((now - last).as_secs_f64() * 1000.0);
            }
            match this.args.scenario {
                Scenario::Stream => {
                    let elapsed = this.started.elapsed().as_secs();
                    this.direction = if elapsed % 4 < 2 { -1.0 } else { 1.0 };
                    this.transcript.scroll_by(px(this.direction * 60.0));
                }
                Scenario::LogScroll => {
                    this.log_pos = (this.log_pos + 137) % LOG_ROWS;
                    this.log.scroll_to_item(this.log_pos, ScrollStrategy::Top);
                }
                _ => {}
            }
            this.mark_dirty(cx);
            this.drive(window, cx);
        });
    }

    fn start_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match term::Terminal::spawn() {
            Ok((terminal, mut wakeups)) => {
                let command = if cfg!(windows) {
                    "while($true){Get-ChildItem -Recurse C:\\Windows\\System32 -ErrorAction SilentlyContinue | Out-Host}\r"
                } else {
                    "while true; do ls -R /usr/lib; done\n"
                };
                terminal.write(command);
                self.terminal = Some(terminal);
                cx.spawn_in(window, async move |this, cx| {
                    use futures::StreamExt as _;
                    while wakeups.next().await.is_some() {
                        while wakeups.try_recv().is_ok() {}
                        let updated = this.update(cx, |this, cx| {
                            if let Some(terminal) = &this.terminal {
                                this.term_lines =
                                    terminal.lines().into_iter().map(Into::into).collect();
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
                self.drive(window, cx);
            }
            Err(error) => {
                self.events.log(
                    serde_json::json!({"event": "terminal_error", "error": error.to_string()}),
                );
            }
        }
    }

    fn decide(&mut self, value: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.decision = Some(value);
        self.dialog_open = false;
        self.events
            .log(serde_json::json!({"event": "decision", "value": value}));
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        self.mark_dirty(cx);
    }

    fn finish(&mut self) {
        let mut frames = self.frames.clone();
        frames.sort_by(|a, b| a.total_cmp(b));
        let pct = |p: f64| {
            frames
                .get(((frames.len() as f64 - 1.0) * p).round() as usize)
                .copied()
        };
        let metrics = serde_json::json!({
            "scenario": format!("{:?}", self.args.scenario),
            "watchdog": self.args.watchdog,
            "frames": frames.len(),
            "p50_ms": pct(0.5),
            "p95_ms": pct(0.95),
            "p99_ms": pct(0.99),
            "max_ms": pct(1.0),
            "renders": self.renders,
        });
        if let Some(path) = &self.args.out {
            let _ = std::fs::write(path, metrics.to_string());
        }
    }

    fn render_transcript(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        list(
            self.transcript.clone(),
            cx.processor(|this, ix: usize, _window, cx| {
                let text = this.messages[ix].clone();
                div()
                    .id(("message", ix))
                    .role(Role::ListItem)
                    .aria_label(text.clone())
                    .w_full()
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(text)
                    .into_any_element()
            }),
        )
        .size_full()
    }

    fn render_log(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        uniform_list(
            "log",
            LOG_ROWS,
            cx.processor(|_, range: std::ops::Range<usize>, _, _| {
                range
                    .map(|ix| {
                        div()
                            .px_2()
                            .whitespace_nowrap()
                            .child(format!("{ix:>6}  test result: ok. 12 passed; 0 failed"))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.log)
        .size_full()
    }

    fn render_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.5))
            .child(
                v_flex()
                    .id("permission")
                    .role(Role::AlertDialog)
                    .aria_label("Permission request: run cargo add serde in C:\\work\\project")
                    .gap_3()
                    .p_4()
                    .w(px(480.))
                    .rounded_lg()
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child("Allow this command?")
                    .child("cargo add serde   (in C:\\work\\project)")
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(Button::new("deny").label("Deny").primary().on_click(
                                cx.listener(|this, _, window, cx| this.decide("deny", window, cx)),
                            ))
                            .child(Button::new("allow").label("Allow once").on_click(
                                cx.listener(|this, _, window, cx| this.decide("allow", window, cx)),
                            )),
                    ),
            )
    }
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.dirty.store(false, Ordering::Release);
        if self.renders == 1 {
            let since_spawn = self.spawned_at_ms.map(|at| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis().saturating_sub(at))
                    .unwrap_or_default()
            });
            self.events.log(serde_json::json!({
                "event": "first_frame",
                "since_spawn_ms": since_spawn.map(|v| v as u64),
                "in_process_ms": self.started.elapsed().as_millis() as u64,
            }));
        }

        let terminal = v_flex()
            .id("terminal")
            .font_family("Consolas")
            .text_size(px(12.))
            .children(
                self.term_lines
                    .iter()
                    .map(|line| div().h(px(15.)).whitespace_nowrap().child(line.clone())),
            );

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(13.))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("transcript")
                            .role(Role::List)
                            .aria_label("Transcript")
                            .w_1_2()
                            .h_full()
                            .child(self.render_transcript(cx)),
                    )
                    .child(
                        v_flex()
                            .w_1_2()
                            .h_full()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(div().flex_1().min_h_0().child(self.render_log(cx)))
                            .child(div().h(px(370.)).overflow_hidden().child(terminal)),
                    ),
            )
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .child(div().flex_1().child(Textarea::new(&self.composer)))
                    .when_some(self.decision, |this, decision| {
                        this.child(format!("Decision: {decision}"))
                    }),
            )
            .when(self.dialog_open, |this| this.child(self.render_dialog(cx)))
    }
}

fn main() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::LibraryLoader::{
            SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        };
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }
    let args = parse_args();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::global_mut(cx).cursor_blink =
                gpui_kit::component::input::CursorBlink::blinking(Duration::from_millis(500))
                    .with_idle_timeout(Duration::from_secs(5));
            gpui_kit::component::Theme::sync_base(cx);
            let bounds = Bounds::centered(None, size(px(1000.), px(700.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Orchestre spike".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Spike::new(args, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
