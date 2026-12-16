use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Connect(#[from] ConnectError),
    #[error(transparent)]
    Send(#[from] SendError),
    #[error(transparent)]
    Recv(#[from] RecvError),
    #[error("timeout")]
    Timeout,
    #[error("desktop command failed: {message}")]
    Command { exit_code: Option<i32>, message: String },
    #[error(transparent)]
    Dir(#[from] fastab_util::directories::DirectoryError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[cfg(unix)]
    #[error(transparent)]
    Nix(#[from] nix::Error),
}

#[derive(Debug, Error)]
pub enum ConnectError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("timeout connecting to socket")]
    Timeout,
    #[error("invalid permissions on socket dir")]
    IncorrectSocketPermissions,
}

#[derive(Debug, Error)]
pub enum SendError {
    #[error(transparent)]
    Encode(#[from] fastab_proto::FigMessageEncodeError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Error)]
pub enum RecvError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Parse(#[from] fastab_proto::FigMessageParseError),
    #[error(transparent)]
    Decode(#[from] fastab_proto::prost::DecodeError),
    #[error("invalid message type")]
    InvalidMessageType,
}

impl RecvError {
    pub fn is_disconnect(&self) -> bool {
        if let RecvError::Io(io) = self {
            #[cfg(windows)]
            {
                // Windows error code
                let wsaeconnreset = 10054;
                if let Some(err) = io.raw_os_error() {
                    if err == wsaeconnreset {
                        return true;
                    }
                }
            }
            matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
            )
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use fastab_proto::prost::Message as _;

    use super::*;

    #[test]
    fn is_disconnect() {
        let malformed = fastab_proto::local::LocalMessage::decode([0xff].as_slice()).unwrap_err();
        assert!(!RecvError::Decode(malformed).is_disconnect());
        assert!(RecvError::Io(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "error")).is_disconnect());
        assert!(!RecvError::Io(std::io::Error::new(std::io::ErrorKind::WouldBlock, "error")).is_disconnect());
    }
}
