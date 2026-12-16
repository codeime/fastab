use std::io::{Write as _, stdout};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const FRAMES: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";
const INTERVAL: Duration = Duration::from_millis(80);

/// Turns in front of a message on the current line until it is dropped, and then
/// clears that line.
pub struct Spinner {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Spinner {
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        let (stop, stopped) = channel::<()>();
        let thread = thread::spawn(move || {
            for frame in FRAMES.chars().cycle() {
                // A terminal that went away ends the command some other way.
                let _ = write!(stdout(), "\r{frame} {message}");
                let _ = stdout().flush();
                if stopped.recv_timeout(INTERVAL) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
            let _ = write!(stdout(), "\r\x1b[2K");
            let _ = stdout().flush();
        });
        Self {
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        // Hanging up is what the thread waits for.
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spinner_stops_when_it_is_dropped() {
        let spinner = Spinner::new("Loading");
        thread::sleep(INTERVAL * 2);
        drop(spinner);
    }
}
