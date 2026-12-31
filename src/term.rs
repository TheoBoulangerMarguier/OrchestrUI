//! User shell in a PTY. OSC 52 clipboard access is disabled.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Osc52, Term};
use alacritty_terminal::tty;
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::sync::Arc;

#[derive(Clone)]
pub struct Proxy(UnboundedSender<()>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        if matches!(event, Event::Wakeup) {
            let _ = self.0.unbounded_send(());
        }
    }
}

struct Size {
    lines: usize,
    cols: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

const LINES: usize = 24;
const COLS: usize = 100;

pub struct Terminal {
    term: Arc<FairMutex<Term<Proxy>>>,
    sender: EventLoopSender,
}

impl Terminal {
    pub fn spawn(scrollback: usize) -> std::io::Result<(Self, UnboundedReceiver<()>)> {
        let (tx, rx) = unbounded();
        let window_size = WindowSize {
            num_lines: LINES as u16,
            num_cols: COLS as u16,
            cell_width: 8,
            cell_height: 16,
        };
        let shell = if cfg!(windows) {
            tty::Shell::new(
                "powershell.exe".into(),
                vec!["-NoLogo".into(), "-NoProfile".into()],
            )
        } else {
            tty::Shell::new("bash".into(), vec!["--norc".into()])
        };
        let options = tty::Options {
            shell: Some(shell),
            ..Default::default()
        };
        let pty = tty::new(&options, window_size, 0)?;
        let proxy = Proxy(tx);
        let config = Config {
            scrolling_history: scrollback,
            osc52: Osc52::Disabled,
            ..Default::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &Size {
                lines: LINES,
                cols: COLS,
            },
            proxy.clone(),
        )));
        let event_loop = EventLoop::new(term.clone(), proxy, pty, false, false)?;
        let sender = event_loop.channel();
        let _ = event_loop.spawn();
        Ok((Self { term, sender }, rx))
    }

    pub fn write(&self, text: &str) {
        self.write_bytes(text.as_bytes());
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        let _ = self.sender.send(Msg::Input(bytes.to_vec().into()));
    }

    pub fn lines(&self) -> Vec<String> {
        let term = self.term.lock();
        let grid = term.grid();
        (0..LINES)
            .map(|line| {
                let row = &grid[Line(line as i32)];
                let text: String = (0..COLS).map(|col| row[Column(col)].c).collect();
                text.trim_end().to_string()
            })
            .collect()
    }
}
