//! HTTP through the system's URL loading, which knows the user's proxy and
//! certificates. Everything here blocks: call it from `spawn_blocking`.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{
    NSData, NSError, NSMutableURLRequest, NSString, NSURL, NSURLResponse, NSURLSession, NSURLSessionConfiguration,
};

/// What a transfer the caller gave up on ends with.
pub(crate) const CANCELLED: &str = "cancelled";

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// The body at `url`, which has `timeout` to arrive.
pub(crate) fn get(url: &str, accept: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    autoreleasepool(|_| {
        let request = request(url, Some(accept))?;
        let session = session(Some(timeout));
        let (sender, outcome) = mpsc::channel();
        let handler = RcBlock::new(
            move |data: *mut NSData, response: *mut NSURLResponse, error: *mut NSError| {
                // SAFETY: each is null or an object that outlives this call.
                let body = unsafe {
                    ended(response, error).map(|()| data.as_ref().map_or_else(Vec::new, |data| data.bytes().to_vec()))
                };
                let _ = sender.send(body);
            },
        );
        // SAFETY: the handler only touches what it owns and its arguments, so
        // any thread may call it.
        unsafe {
            session
                .dataTaskWithRequest_completionHandler(&request, &handler)
                .resume();
            session.finishTasksAndInvalidate();
        }
        outcome.recv().unwrap_or_else(|_| Err(CANCELLED.to_owned()))
    })
}

/// Saves what is at `url` as `file`. `progress` is told the bytes received and
/// expected a few times a second, and ends the transfer by returning false.
pub(crate) fn download(
    url: &str,
    file: &Path,
    mut progress: impl FnMut(u64, Option<u64>) -> bool,
) -> Result<(), String> {
    autoreleasepool(|_| {
        let request = request(url, None)?;
        let session = session(None);
        let (sender, outcome) = mpsc::channel();
        let target = file.to_owned();
        let handler = RcBlock::new(
            move |location: *mut NSURL, response: *mut NSURLResponse, error: *mut NSError| {
                // SAFETY: as in `get`. The file at `location` is deleted when
                // this returns, so it has to be moved here.
                let saved = unsafe { ended(response, error).and_then(|()| keep(location, &target)) };
                let _ = sender.send(saved);
            },
        );
        // SAFETY: as in `get`.
        let task = unsafe {
            let task = session.downloadTaskWithRequest_completionHandler(&request, &handler);
            task.resume();
            session.finishTasksAndInvalidate();
            task
        };
        let mut cancelled = false;
        loop {
            let ended = outcome.recv_timeout(PROGRESS_INTERVAL);
            // SAFETY: a task's counters may be read from any thread.
            let (received, expected) = unsafe { (task.countOfBytesReceived(), task.countOfBytesExpectedToReceive()) };
            let expected = u64::try_from(expected).ok().filter(|expected| *expected > 0);
            let wanted = cancelled || progress(u64::try_from(received).unwrap_or(0), expected);
            match ended {
                Ok(saved) if cancelled || !wanted => {
                    // It can have arrived whole all the same.
                    if saved.is_ok() {
                        let _ = std::fs::remove_file(file);
                    }
                    return Err(CANCELLED.to_owned());
                },
                Ok(saved) => return saved,
                Err(RecvTimeoutError::Disconnected) => return Err(CANCELLED.to_owned()),
                Err(RecvTimeoutError::Timeout) if !wanted => {
                    cancelled = true;
                    // SAFETY: the handler is still called, with an error.
                    unsafe { task.cancel() };
                },
                Err(RecvTimeoutError::Timeout) => {},
            }
        }
    })
}

fn request(url: &str, accept: Option<&str>) -> Result<Retained<NSMutableURLRequest>, String> {
    let agent = format!("fastab/{}", env!("CARGO_PKG_VERSION"));
    // SAFETY: plain setters on an object nobody else has yet.
    unsafe {
        let address =
            NSURL::URLWithString(&NSString::from_str(url)).ok_or_else(|| format!("Invalid address: {url}"))?;
        let mut request = NSMutableURLRequest::requestWithURL(&address);
        let mut set = |name: &str, value: &str| {
            request.setValue_forHTTPHeaderField(Some(&NSString::from_str(value)), &NSString::from_str(name));
        };
        set("User-Agent", &agent);
        if let Some(accept) = accept {
            set("Accept", accept);
        }
        Ok(request)
    }
}

/// Keeps nothing on disk. Without a limit on the whole transfer, one still ends
/// when no data arrives for a minute.
fn session(timeout: Option<Duration>) -> Retained<NSURLSession> {
    // SAFETY: plain setters, and the session copies its configuration.
    unsafe {
        let configuration = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        if let Some(timeout) = timeout {
            configuration.setTimeoutIntervalForResource(timeout.as_secs_f64());
        }
        NSURLSession::sessionWithConfiguration(&configuration)
    }
}

/// # Safety
///
/// Both are null or valid.
unsafe fn ended(response: *mut NSURLResponse, error: *mut NSError) -> Result<(), String> {
    // SAFETY: by this function's own contract.
    unsafe {
        if let Some(error) = error.as_ref() {
            return Err(error.localizedDescription().to_string());
        }
        let Some(response) = response.as_ref() else {
            return Err("The server did not answer".to_owned());
        };
        // Other schemes, which a redirect can lead to, have no status.
        let is_http: bool = objc2::msg_send![response, isKindOfClass: objc2::class!(NSHTTPURLResponse)];
        if !is_http {
            return Err("The server did not answer in HTTP".to_owned());
        }
        let status: isize = objc2::msg_send![response, statusCode];
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!("HTTP {status}"))
        }
    }
}

/// # Safety
///
/// `location` is null or valid.
unsafe fn keep(location: *mut NSURL, target: &Path) -> Result<(), String> {
    // SAFETY: by this function's own contract.
    let path = unsafe { location.as_ref().and_then(|location| location.path()) };
    let path = PathBuf::from(path.ok_or("The download left no file")?.to_string());
    std::fs::rename(&path, target)
        // Another volume.
        .or_else(|_| std::fs::copy(&path, target).map(|_| ()))
        .map_err(|err| format!("Failed to save the download: {err}"))
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    use super::*;

    /// Answers one request with `head` and `body`, and returns what was asked.
    /// `holds` keeps the connection open without sending the rest.
    fn serve(head: &str, body: Vec<u8>, holds: bool) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        let head = head.to_owned();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = Vec::new();
            let mut buffer = [0; 4096];
            while !asked.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0);
                asked.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
            if holds {
                // Until the client hangs up.
                let _ = stream.read(&mut buffer);
            }
            String::from_utf8(asked).unwrap()
        });
        (address, server)
    }

    #[test]
    fn a_body_is_read_and_the_request_says_who_asks() {
        let (url, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n", b"[]".to_vec(), false);
        let body = get(&url, "application/vnd.github+json", Duration::from_secs(20)).unwrap();
        assert_eq!(body, b"[]");
        let asked = server.join().unwrap();
        assert!(
            asked.contains(&format!("User-Agent: fastab/{}", env!("CARGO_PKG_VERSION"))),
            "{asked}"
        );
        assert!(asked.contains("Accept: application/vnd.github+json"), "{asked}");
    }

    #[test]
    fn a_status_that_is_no_success_is_an_error() {
        let refusal = "HTTP/1.1 403 Forbidden\r\nContent-Length: 4\r\n\r\n";
        let (url, server) = serve(refusal, b"nope".to_vec(), false);
        assert_eq!(get(&url, "*/*", Duration::from_secs(20)), Err("HTTP 403".to_owned()));
        server.join().unwrap();

        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("update.dmg");
        let (url, server) = serve(refusal, b"nope".to_vec(), false);
        assert_eq!(download(&url, &file, |_, _| true), Err("HTTP 403".to_owned()));
        assert!(!file.exists());
        server.join().unwrap();
    }

    #[test]
    fn a_download_is_saved_whole_and_reports_its_size() {
        let body: Vec<u8> = (0..300_000u32).map(|index| index as u8).collect();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
        let (url, server) = serve(&head, body.clone(), false);
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("update.dmg");
        let mut last = (0, None);
        download(&url, &file, |received, expected| {
            last = (received, expected);
            true
        })
        .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), body);
        assert_eq!(last, (body.len() as u64, Some(body.len() as u64)));
        server.join().unwrap();
    }

    #[test]
    fn an_answer_that_is_not_http_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        std::fs::write(&source, "text").unwrap();
        let url = format!("file://{}", source.display());
        assert!(get(&url, "*/*", Duration::from_secs(20)).is_err());
    }

    #[test]
    fn a_download_given_up_at_the_last_moment_leaves_no_file() {
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n";
        let (url, server) = serve(head, b"text".to_vec(), false);
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("update.dmg");
        // Wanted until all of it is here.
        assert_eq!(
            download(&url, &file, |received, _| received < 4),
            Err(CANCELLED.to_owned())
        );
        assert!(!file.exists());
        server.join().unwrap();
    }

    #[test]
    fn a_download_can_be_given_up() {
        let (url, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n", vec![0; 10], true);
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("update.dmg");
        assert_eq!(download(&url, &file, |_, _| false), Err(CANCELLED.to_owned()));
        assert!(!file.exists());
        server.join().unwrap();
    }
}
