//! Client-server protocol types and frame handling.

use std::io::{self, Read, Write};

use serde::{Serialize, de::DeserializeOwned};

/// Maximum JSON payload size for a single frame.
pub const MAX_FRAME_SIZE: usize = 65_536;

/// Reads one length-prefixed JSON frame.
pub fn read_frame<R, T>(reader: &mut R) -> Result<T, FrameError>
where
    R: Read,
    T: DeserializeOwned,
{
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(length));
    }

    let mut payload = vec![0; length];
    reader.read_exact(&mut payload)?;
    Ok(serde_json::from_slice(&payload)?)
}

/// Writes one length-prefixed JSON frame and flushes it.
pub fn write_frame<W, T>(writer: &mut W, value: &T) -> Result<(), FrameError>
where
    W: Write,
    T: Serialize,
{
    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FrameError::TooLarge(payload.len()));
    }

    let length = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge(payload.len()))?;
    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Errors returned by the frame codec.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// An I/O error interrupted frame transfer.
    #[error("frame I/O failed")]
    Io(#[from] io::Error),
    /// The frame payload was larger than the contract limit.
    #[error("frame payload of {0} bytes exceeds the limit")]
    TooLarge(usize),
    /// The payload was not valid JSON for the requested type.
    #[error("frame payload is invalid JSON")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, Read};

    use serde::{Deserialize, Serialize};

    use super::{FrameError, MAX_FRAME_SIZE, read_frame, write_frame};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Message {
        text: String,
    }

    struct Fragmented<R>(R);

    impl<R: Read> Read for Fragmented<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let length = buf.len().min(2);
            self.0.read(&mut buf[..length])
        }
    }

    #[test]
    fn frame_round_trip_handles_fragmented_reads_and_combined_frames() {
        let first = Message {
            text: "hello 🌍".into(),
        };
        let second = Message {
            text: "second".into(),
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &first).expect("first frame should write");
        write_frame(&mut bytes, &second).expect("second frame should write");

        let mut reader = Fragmented(Cursor::new(bytes));
        assert_eq!(read_frame::<_, Message>(&mut reader).unwrap(), first);
        assert_eq!(read_frame::<_, Message>(&mut reader).unwrap(), second);
    }

    #[test]
    fn oversized_frame_is_rejected_before_payload_read() {
        let mut bytes = Cursor::new(((MAX_FRAME_SIZE + 1) as u32).to_be_bytes());
        assert!(matches!(
            read_frame::<_, Message>(&mut bytes),
            Err(FrameError::TooLarge(size)) if size == MAX_FRAME_SIZE + 1
        ));
        assert_eq!(bytes.position(), 4);
    }

    #[test]
    fn oversized_json_is_rejected_before_writing() {
        let message = Message {
            text: "x".repeat(MAX_FRAME_SIZE),
        };
        let mut output = Vec::new();
        assert!(matches!(
            write_frame(&mut output, &message),
            Err(FrameError::TooLarge(_))
        ));
        assert!(output.is_empty());
    }
}
