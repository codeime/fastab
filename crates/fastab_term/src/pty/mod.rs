use std::io::{self, ErrorKind};

use anyhow::Result;
use async_trait::async_trait;
use bytes::{Buf, BytesMut};
use portable_pty::{Child, PtySize};
use tracing::error;

pub mod cmdbuilder;
pub use cmdbuilder::CommandBuilder;

pub mod unix;

/// One step of [`AsyncMasterPty::read_or_write`]. A failed read is that call's
/// own error, so that a failed write cannot end the reading.
pub enum PtyTransfer {
    Read(usize),
    Wrote(io::Result<usize>),
}

#[async_trait]
pub trait AsyncMasterPty {
    async fn read(&mut self, buff: &mut [u8]) -> io::Result<usize>;
    async fn write(&mut self, buff: &[u8]) -> io::Result<usize>;
    /// Writes some of `input` or reads into `buff`, whichever the PTY allows
    /// first. With no input it only reads. Cancel safe.
    async fn read_or_write(&mut self, buff: &mut [u8], input: &[u8]) -> io::Result<PtyTransfer>;
    fn resize(&self, size: PtySize) -> Result<()>;
}

#[async_trait]
pub trait AsyncMasterPtyExt: AsyncMasterPty {
    async fn write_all(&mut self, mut buff: &[u8]) -> io::Result<()> {
        while !buff.is_empty() {
            match self.write(buff).await {
                Ok(0) => {
                    return Err(std::io::Error::new(
                        ErrorKind::WriteZero,
                        "failed to write whole buffer",
                    ));
                },
                Ok(n) => buff = &buff[n..],
                Err(ref e) if e.kind() == ErrorKind::Interrupted => {},
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl<T: AsyncMasterPty + ?Sized> AsyncMasterPtyExt for T {}

/// What [`QueuedPty::next`] did.
pub enum PtyEvent {
    /// This much output was read; 0 is the end of it.
    Output(usize),
    /// Queued input moved on.
    InputWritten,
}

/// The PTY as the main loop uses it: a write is queued and [`next`](Self::next)
/// sends it while it reads.
///
/// The kernel holds about 1 KB of unread input. Waiting for room without
/// reading hangs the tab for good once the program in front stops reading to
/// wait for room for its own output, as `cat` does with a large paste.
pub struct QueuedPty {
    pty: Box<dyn AsyncMasterPty + Send + Sync>,
    input: BytesMut,
}

impl QueuedPty {
    const INPUT_LIMIT: usize = 64 * 1024;

    pub fn new(pty: Box<dyn AsyncMasterPty + Send + Sync>) -> Self {
        Self {
            pty,
            input: BytesMut::new(),
        }
    }

    /// Whether to take more input from the terminal. A program that does not
    /// read leaves the rest there, as it would without this process.
    pub fn has_room(&self) -> bool {
        self.input.len() < Self::INPUT_LIMIT
    }

    /// Cancel safe: input leaves the queue only once it was written.
    pub async fn next(&mut self, buff: &mut [u8]) -> io::Result<PtyEvent> {
        let transfer = self.pty.read_or_write(buff, &self.input).await?;
        match transfer {
            PtyTransfer::Read(size) => return Ok(PtyEvent::Output(size)),
            PtyTransfer::Wrote(Ok(size)) if size > 0 => self.input.advance(size),
            PtyTransfer::Wrote(Err(err)) if err.kind() == ErrorKind::Interrupted => {},
            PtyTransfer::Wrote(result) => {
                // The shell is gone. What it printed last is still to be read.
                error!(?result, unsent = self.input.len(), "Failed to write input to the PTY");
                self.input.clear();
            },
        }
        if self.input.is_empty() {
            // `advance` hides what it passed from `capacity`, so a large paste
            // would stay allocated unseen.
            self.input = BytesMut::new();
        }
        Ok(PtyEvent::InputWritten)
    }

    /// Sends what is queued before the PTY closes. Nobody is left to see the
    /// output, and a program that does not read must not keep this process.
    pub async fn finish_input(&mut self, limit: std::time::Duration) {
        let mut output = vec![0; 4096];
        let _ = tokio::time::timeout(limit, async {
            while !self.input.is_empty() {
                if matches!(self.next(&mut output).await, Ok(PtyEvent::Output(0)) | Err(_)) {
                    break;
                }
            }
        })
        .await;
    }
}

#[async_trait]
impl AsyncMasterPty for QueuedPty {
    async fn read(&mut self, buff: &mut [u8]) -> io::Result<usize> {
        self.pty.read(buff).await
    }

    async fn write(&mut self, buff: &[u8]) -> io::Result<usize> {
        self.input.extend_from_slice(buff);
        Ok(buff.len())
    }

    async fn read_or_write(&mut self, buff: &mut [u8], input: &[u8]) -> io::Result<PtyTransfer> {
        self.pty.read_or_write(buff, input).await
    }

    fn resize(&self, size: PtySize) -> Result<()> {
        self.pty.resize(size)
    }
}

pub trait MasterPty {
    fn get_async_master_pty(self: Box<Self>) -> Result<Box<dyn AsyncMasterPty + Send + Sync>>;
}

pub trait SlavePty {
    fn spawn_command(&self, builder: CommandBuilder) -> Result<Box<dyn Child + Send + Sync>>;
    fn get_name(&self) -> Option<String>;
}

pub struct PtyPair {
    // slave is listed first so that it is dropped first.
    // The drop order is stable and specified by rust rfc 1857
    pub slave: Box<dyn SlavePty + Send>,
    pub master: Box<dyn MasterPty + Send>,
}
