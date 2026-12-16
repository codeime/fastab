//! Protocol buffer definitions

pub mod fig;
pub mod fig_common;
pub mod figterm;
pub mod hooks;
pub mod local;
pub mod mux;
pub(crate) mod proto;
pub mod remote_hooks;
pub mod util;
use std::fmt::Debug;
use std::mem::size_of;
use std::num::TryFromIntError;

use bytes::{Buf, Bytes, BytesMut};
pub use prost;
use prost::{DecodeError, EncodeError, Message};
use thiserror::Error;

pub mod remote {
    pub use crate::proto::remote::*;
}

/// Maximum encoded frame, including its fixed header. Match the existing
/// desktop/PTY outbox budget and reject a size before buffering its body.
pub const MAX_FIG_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const FIG_MESSAGE_HEADER_BYTES: usize = 18;
const MAX_FIG_MESSAGE_BODY_BYTES: usize = MAX_FIG_MESSAGE_BYTES - FIG_MESSAGE_HEADER_BYTES;

const HEADER: &[u8; 10] = b"\x1b@fig-pbuf";

/// A fig message
///
/// The format of a fig message is:
///
///   - The header `\x1b@`
///   - The type of the message, `fig-pbuf`
///   - The length of the remainder of the message encoded as a big endian u64
///   - The message, encoded as protobuf
#[derive(Debug, Clone)]
pub struct FigMessage {
    pub inner: Bytes,
}

#[derive(Debug)]
pub enum FigMessageComponent {
    Header,
    BodySize,
    Body,
}

#[derive(Debug, Error)]
pub enum FigMessageParseError {
    /// The missing component and the needed bytes
    #[error("incomplete message, missing {0:?}")]
    Incomplete(FigMessageComponent, usize),
    #[error("invalid message header {0} (raw type {1})")]
    InvalidHeader(String, String),
    #[error("invalid message type")]
    InvalidMessageType([u8; 8]),
    #[error("message body is too large: {0} bytes")]
    BodyTooLarge(u64),
    #[error("failed to convert int: {0}")]
    TryFromInt(#[from] TryFromIntError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Error)]
pub enum FigMessageEncodeError {
    #[error("message body is too large: {0} bytes")]
    BodyTooLarge(usize),
    #[error(transparent)]
    IntError(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    ProstEncode(#[from] EncodeError),
    #[error(transparent)]
    IoError(#[from] std::io::Error),
}

impl FigMessage {
    pub fn encode_buf(&self, dst: &mut BytesMut) -> Result<(), FigMessageEncodeError> {
        let body = &self.inner;
        Self::encode_header(dst, body.len())?;
        dst.extend_from_slice(body);
        Ok(())
    }

    /// Write the frame header for a `body_len`-byte body and reserve room for
    /// that body. An oversized body is rejected before `dst` is touched.
    fn encode_header(dst: &mut BytesMut, body_len: usize) -> Result<(), FigMessageEncodeError> {
        if body_len > MAX_FIG_MESSAGE_BODY_BYTES {
            return Err(FigMessageEncodeError::BodyTooLarge(body_len));
        }
        let message_len: u64 = body_len.try_into()?;
        let message_len_be = message_len.to_be_bytes();

        dst.reserve(HEADER.len() + message_len_be.len() + body_len);
        dst.extend_from_slice(HEADER);
        dst.extend_from_slice(&message_len_be);
        Ok(())
    }

    pub fn encode(body: Bytes) -> Result<Bytes, FigMessageEncodeError> {
        let mut inner = BytesMut::new();
        Self { inner: body }.encode_buf(&mut inner)?;
        Ok(inner.freeze())
    }

    pub fn parse(src: &mut impl bytes::Buf) -> Result<(usize, FigMessage), FigMessageParseError> {
        if src.remaining() < 10 {
            return Err(FigMessageParseError::Incomplete(
                FigMessageComponent::Header,
                10 - src.remaining(),
            ));
        }

        let mut header = [0; 2];
        src.copy_to_slice(&mut header);
        if header[0] != b'\x1b' || header[1] != b'@' {
            let mut message_type_buf = [0; 8];
            src.copy_to_slice(&mut message_type_buf);
            return Err(FigMessageParseError::InvalidHeader(
                hex::encode(header),
                hex::encode(message_type_buf),
            ));
        }

        let mut message_type_buf = [0; 8];
        src.copy_to_slice(&mut message_type_buf);
        if message_type_buf != HEADER[2..] {
            return Err(FigMessageParseError::InvalidMessageType(message_type_buf));
        }

        if src.remaining() < size_of::<u64>() {
            return Err(FigMessageParseError::Incomplete(
                FigMessageComponent::BodySize,
                size_of::<u64>() - src.remaining(),
            ));
        }

        let body_len = src.get_u64();
        if body_len > MAX_FIG_MESSAGE_BODY_BYTES as u64 {
            return Err(FigMessageParseError::BodyTooLarge(body_len));
        }
        let len: usize = body_len.try_into()?;

        if src.remaining() < len {
            return Err(FigMessageParseError::Incomplete(
                FigMessageComponent::Body,
                len - src.remaining(),
            ));
        }

        let mut inner = vec![0; len];
        src.copy_to_slice(&mut inner);

        let message_len = 10 + size_of::<u64>() + len;

        Ok((
            message_len,
            FigMessage {
                inner: Bytes::from(inner),
            },
        ))
    }

    /// Parse a frame from a contiguous slice without copying the body into a
    /// temporary `Vec<u8>`. Returns `(total_frame_len, body_slice)`.
    pub fn parse_slice(src: &[u8]) -> Result<(usize, &[u8]), (usize, FigMessageParseError)> {
        if src.len() < 10 {
            return Err((
                0,
                FigMessageParseError::Incomplete(FigMessageComponent::Header, 10 - src.len()),
            ));
        }

        if src[0] != b'\x1b' || src[1] != b'@' {
            return Err((
                10,
                FigMessageParseError::InvalidHeader(hex::encode(&src[..2]), hex::encode(&src[2..10])),
            ));
        }

        let message_type_buf: [u8; 8] = src[2..10].try_into().expect("8-byte slice");
        if message_type_buf != HEADER[2..] {
            return Err((10, FigMessageParseError::InvalidMessageType(message_type_buf)));
        }

        let header_len = 10 + size_of::<u64>();
        if src.len() < header_len {
            return Err((
                10,
                FigMessageParseError::Incomplete(FigMessageComponent::BodySize, header_len - src.len()),
            ));
        }

        let body_len = u64::from_be_bytes(src[10..header_len].try_into().expect("8-byte length"));
        if body_len > MAX_FIG_MESSAGE_BODY_BYTES as u64 {
            return Err((header_len, FigMessageParseError::BodyTooLarge(body_len)));
        }
        let len: usize = match body_len.try_into() {
            Ok(len) => len,
            Err(err) => return Err((header_len, FigMessageParseError::TryFromInt(err))),
        };

        let message_len = header_len + len;
        if src.len() < message_len {
            return Err((
                header_len,
                FigMessageParseError::Incomplete(FigMessageComponent::Body, message_len - src.len()),
            ));
        }

        Ok((message_len, &src[header_len..message_len]))
    }

    pub fn decode<T>(self) -> Result<T, DecodeError>
    where
        T: Message + Default,
    {
        T::decode(self.inner.as_ref())
    }
}

impl std::ops::Deref for FigMessage {
    type Target = Bytes;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

/// A trait for types that can be converted to a FigProtobuf
pub trait FigProtobufEncodable: Debug + Send + Sync {
    /// Encodes a protobuf message into a fig message
    fn encode_fastab_protobuf(&self) -> Result<Bytes, FigMessageEncodeError>;
}

impl<T: Message + Debug> FigProtobufEncodable for T {
    fn encode_fastab_protobuf(&self) -> Result<Bytes, FigMessageEncodeError> {
        // Every IPC frame goes through here: encode the body directly behind
        // its header instead of into a separate buffer that is then copied.
        let body_len = self.encoded_len();
        let mut dst = BytesMut::new();
        FigMessage::encode_header(&mut dst, body_len)?;
        self.encode_raw(&mut dst);
        Ok(dst.freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_budget_is_checked_before_waiting_for_the_body() {
        for size in [MAX_FIG_MESSAGE_BODY_BYTES as u64 + 1, u64::MAX] {
            let mut header = b"\x1b@fig-pbuf".to_vec();
            header.extend_from_slice(&size.to_be_bytes());
            assert!(matches!(
                FigMessage::parse(&mut header.as_slice()),
                Err(FigMessageParseError::BodyTooLarge(actual)) if actual == size
            ));
        }
    }

    #[test]
    fn largest_frame_round_trips_and_larger_encoding_does_not_touch_destination() {
        let body = Bytes::from(vec![b'x'; MAX_FIG_MESSAGE_BODY_BYTES]);
        let encoded = FigMessage::encode(body.clone()).unwrap();
        assert_eq!(encoded.len(), MAX_FIG_MESSAGE_BYTES);
        let (length, decoded) = FigMessage::parse(&mut encoded.as_ref()).unwrap();
        assert_eq!(length, MAX_FIG_MESSAGE_BYTES);
        assert_eq!(decoded.inner, body);

        let oversized = FigMessage {
            inner: Bytes::from(vec![0; MAX_FIG_MESSAGE_BODY_BYTES + 1]),
        };
        let mut destination = BytesMut::from(&b"prior frame"[..]);
        assert!(matches!(
            oversized.encode_buf(&mut destination),
            Err(FigMessageEncodeError::BodyTooLarge(_))
        ));
        assert_eq!(&destination[..], b"prior frame");
    }

    fn test_message() -> local::LocalMessage {
        let ctx = local::ShellContext {
            pid: Some(123),
            ttys: Some("/dev/pty123".into()),
            process_name: Some("/bin/bash".into()),
            current_working_directory: Some("/home/user".into()),
            session_id: None,
            terminal: None,
            hostname: None,
            shell_path: Some("/bin/bash".into()),
            wsl_distro: None,
            environment_variables: vec![],
            qterm_version: None,
            preexec: Some(false),
            osc_lock: Some(true),
            alias: Some("alias abc='abc d'\n".into()),
        };
        let hook = hooks::new_edit_buffer_hook(Some(ctx), "test", 2, 3, None);
        hooks::hook_to_message(hook)
    }

    #[test]
    fn test_to_fig_pbuf() {
        let message = test_message();
        assert_eq!(&message.encode_fastab_protobuf().unwrap()[..10], b"\x1b@fig-pbuf");
    }

    #[test]
    fn single_buffer_protobuf_frame_matches_the_framed_body() {
        let message = test_message();
        let expected = FigMessage::encode(message.encode_to_vec().into()).unwrap();
        assert_eq!(message.encode_fastab_protobuf().unwrap(), expected);
    }

    #[test]
    fn a_frame_round_trips_through_either_parser() {
        let message = test_message();
        let encoded = message.encode_fastab_protobuf().unwrap();

        let (length, body) = FigMessage::parse_slice(&encoded).unwrap();
        assert_eq!(length, encoded.len());
        assert_eq!(local::LocalMessage::decode(body).unwrap(), message);

        let (length, frame) = FigMessage::parse(&mut encoded.as_ref()).unwrap();
        assert_eq!(length, encoded.len());
        assert_eq!(frame.decode::<local::LocalMessage>().unwrap(), message);
    }

    #[test]
    fn other_message_types_are_refused() {
        for kind in [b"fig-json", b"fig-mpak"] {
            let mut frame = b"\x1b@".to_vec();
            frame.extend_from_slice(kind);
            frame.extend_from_slice(&2u64.to_be_bytes());
            frame.extend_from_slice(b"{}");
            assert!(matches!(
                FigMessage::parse_slice(&frame),
                Err((10, FigMessageParseError::InvalidMessageType(_)))
            ));
            assert!(matches!(
                FigMessage::parse(&mut frame.as_slice()),
                Err(FigMessageParseError::InvalidMessageType(_))
            ));
        }
    }
}
