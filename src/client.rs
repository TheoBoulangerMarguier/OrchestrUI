//! GUI-side protocol client. Reads frames on a background thread.

use crate::frames::{read_server, write_command, FrameError};
use crate::model::SessionView;
use crate::transport::Stream;
use orchestre_protocol::{Command, ServerMessage, PROTOCOL_MAJOR, PROTOCOL_MINOR};
use std::io::BufReader;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

pub struct Client {
    commands: Sender<Command>,
    events: Receiver<ServerMessage>,
}

impl Client {
    pub fn connect(stream: impl Stream + 'static) -> Result<Self, FrameError> {
        let reader_stream = stream.try_clone_box().map_err(FrameError::Io)?;
        let mut writer = stream;
        write_command(
            &mut writer,
            &Command::Hello {
                major: PROTOCOL_MAJOR,
                minor: PROTOCOL_MINOR,
                client: "orchestre-gui".into(),
            },
        )?;

        let (command_tx, command_rx) = mpsc::channel::<Command>();
        let (event_tx, event_rx) = mpsc::channel::<ServerMessage>();

        thread::spawn(move || {
            while let Ok(command) = command_rx.recv() {
                if write_command(&mut writer, &command).is_err() {
                    break;
                }
            }
        });

        thread::spawn(move || {
            let mut reader = BufReader::new(reader_stream);
            loop {
                match read_server(&mut reader) {
                    Ok(Some(message)) => {
                        if event_tx.send(message).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(FrameError::Io(error))
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            commands: command_tx,
            events: event_rx,
        })
    }

    pub fn send(&self, command: Command) -> Result<(), FrameError> {
        self.commands
            .send(command)
            .map_err(|_| FrameError::Io(std::io::Error::other("client writer stopped")))
    }

    pub fn drain(&self, view: &mut SessionView) -> usize {
        let mut n = 0;
        while let Ok(message) = self.events.try_recv() {
            view.apply(&message);
            n += 1;
        }
        n
    }
}

/// Drive a client until `pred` is true or the attempt budget runs out.
pub fn wait_until(
    client: &Client,
    view: &mut SessionView,
    mut pred: impl FnMut(&SessionView) -> bool,
) {
    for _ in 0..250 {
        client.drain(view);
        if pred(view) {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}
