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
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(newline) = available.iter().position(|&byte| byte == b'\n') {
            let take = newline + 1;
            // The newline may sit one byte past the cap. Anything longer is refused
            // before the rest of the line is read.
            if buf.len() + newline > MAX_FRAME_BYTES {
                return Err(FrameError::TooLong);
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            break;
        }
        if buf.len() + available.len() > MAX_FRAME_BYTES {
            return Err(FrameError::TooLong);
        }
        let take = available.len();
        buf.extend_from_slice(available);
        reader.consume(take);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
        if buf.last() == Some(&b'\r') {
            buf.pop();
        }
    }
    if buf.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLong);
    }
    String::from_utf8(buf).map(Some).map_err(|error| {
        FrameError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    })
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

    #[test]
    fn read_line_keeps_a_short_frame_and_strips_crlf() {
        let mut cursor = Cursor::new(b"{\"type\":\"hello\"}\r\nnext\n".to_vec());
        assert_eq!(
            read_line(&mut cursor).unwrap().as_deref(),
            Some("{\"type\":\"hello\"}")
        );
        assert_eq!(read_line(&mut cursor).unwrap().as_deref(), Some("next"));
    }

    #[test]
    fn read_line_accepts_a_frame_at_the_cap() {
        let mut input = vec![b'a'; MAX_FRAME_BYTES];
        input.push(b'\n');
        let mut cursor = Cursor::new(input);
        let line = read_line(&mut cursor).unwrap().unwrap();
        assert_eq!(line.len(), MAX_FRAME_BYTES);
    }

    #[test]
    fn read_line_stops_at_the_frame_cap_before_the_line_ends() {
        let extra = 256 * 1024;
        let mut input = vec![b'a'; MAX_FRAME_BYTES + extra];
        input.push(b'\n');
        let total = input.len();
        let mut reader = Counting {
            inner: Cursor::new(input),
            read: 0,
        };
        let error = read_line(&mut std::io::BufReader::new(&mut reader)).unwrap_err();
        assert!(matches!(error, FrameError::TooLong));
        assert!(
            reader.read < total,
            "reader consumed {} of {} bytes",
            reader.read,
            total
        );
        assert!(
            reader.read <= MAX_FRAME_BYTES + 8 * 1024,
            "reader buffered past the cap: {}",
            reader.read
        );
    }

    struct Counting<R> {
        inner: R,
        read: usize,
    }

    impl<R: std::io::Read> std::io::Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n;
            Ok(n)
        }
    }
}
