//! One JSON object per line. A line over the protocol cap is refused.

use orchestre_protocol::{Command, ServerMessage, MAX_FRAME_BYTES};
use std::io::{BufRead, Write};

#[derive(Debug)]
pub enum FrameError {
    Io(std::io::Error),
    TooLong,
    Json(serde_json::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::TooLong => write!(f, "frame longer than {MAX_FRAME_BYTES} bytes"),
            Self::Json(error) => write!(f, "{error}"),
        }
    }
}

impl From<std::io::Error> for FrameError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn write_command(writer: &mut impl Write, command: &Command) -> Result<(), FrameError> {
    let line = serde_json::to_string(command).map_err(FrameError::Json)?;
    write_line(writer, &line)
}

pub fn write_server(writer: &mut impl Write, message: &ServerMessage) -> Result<(), FrameError> {
    write_line(writer, &message.to_line())
}

fn write_line(writer: &mut impl Write, line: &str) -> Result<(), FrameError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLong);
    }
    writer.write_all(line.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

pub fn read_line(reader: &mut impl BufRead) -> Result<Option<String>, FrameError> {
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if line.len() > MAX_FRAME_BYTES + 1 {
        return Err(FrameError::TooLong);
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(line))
}

pub fn read_command(reader: &mut impl BufRead) -> Result<Option<Command>, FrameError> {
    match read_line(reader)? {
        None => Ok(None),
        Some(line) => serde_json::from_str(&line)
            .map(Some)
            .map_err(FrameError::Json),
    }
}

pub fn read_server(reader: &mut impl BufRead) -> Result<Option<ServerMessage>, FrameError> {
    match read_line(reader)? {
        None => Ok(None),
        Some(line) => ServerMessage::parse(&line)
            .map(Some)
            .map_err(FrameError::Json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchestre_protocol::Command;
    use std::io::Cursor;

    #[test]
    fn command_round_trip() {
        let mut buf = Vec::new();
        write_command(
            &mut buf,
            &Command::SendMessage {
                text: "hello".into(),
            },
        )
        .unwrap();
        let mut cursor = Cursor::new(buf);
        let command = read_command(&mut cursor).unwrap().unwrap();
        assert_eq!(
            command,
            Command::SendMessage {
                text: "hello".into()
            }
        );
    }
}
