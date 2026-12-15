//! Settings runs in a process of its own, which exits when its window closes.
//!
//! Opening the window leaves 9 to 12 MB in whichever process hosted it, and
//! almost none of that is ours: AppKit, CoreText, CoreGraphics and the framework
//! data pages they dirty never give it back (measured in AGENTS.md). So the
//! desktop app opens no window but the overlay. It asks for Settings here, and
//! everything the window allocated leaves with the process.
//!
//! The desktop app starts the process through LaunchServices (`open -n`), the
//! only launch a GUI app is known to behave under on macOS 27, and which also
//! activates it and applies `LSEnvironment`. Such a process inherits no
//! descriptors, so the two talk over a private socket, one JSON value per line.
//! That connection is also the lifetime: when the desktop app goes away for any
//! reason, the Settings process sees EOF and exits.
//!
//! The window is the native app in `macos/`, bundled as [`NATIVE_APP`]. It only
//! draws: everything it asks for is done here, by its [`Session`].

use std::borrow::Cow;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use fastab_util::directories;
use serde::{Deserialize, Serialize};
use tao::event_loop::ControlFlow;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader as AsyncBufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream as AsyncUnixStream};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::EventLoopProxy;
use crate::event::{Event, WindowEvent};
use crate::settings_session::{Session, SessionEvent};
use crate::webview::DASHBOARD_ID;

const SETTINGS_WINDOW_FLAG: &str = "--settings-window";

/// How long a launched process has to connect before the desktop app gives up
/// on it. It connects before it opens anything, so this only bounds a launch
/// that failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How soon a grant changed in System Settings shows in the window.
const ACCESSIBILITY_POLL: Duration = Duration::from_millis(800);

/// From the desktop app to the Settings process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) enum HostMessage {
    /// Bring the window forward, on `path`'s page when one is named.
    Show {
        path: Option<String>,
    },
    Close,
    /// A permission may have changed outside the window. The session checks
    /// again; the window only hears of the result.
    RefreshPermissions,
}

/// From the Settings process to the desktop app. Everything else the window
/// sends is a [`Request`](crate::settings_session::Request).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum HelperMessage {
    /// A `Show` was carried out.
    Shown,
    /// "Quit Fastab" in the window's menu means the whole app.
    Quit,
}

fn encode(message: &impl Serialize) -> Vec<u8> {
    let mut line = serde_json::to_vec(message).expect("a message is plain data");
    line.push(b'\n');
    line
}

/// The desktop app's handle on a running Settings process.
pub(crate) struct SettingsProcess {
    commands: mpsc::UnboundedSender<HostMessage>,
    events: mpsc::UnboundedSender<SessionEvent>,
}

const NATIVE_APP: &str = "Contents/Helpers/FastabSettings.app";

impl SettingsProcess {
    /// Start a process. Messages sent before it connects wait for it. Has to be
    /// called with the tokio runtime entered, which the UI thread always is.
    pub(crate) fn launch(proxy: EventLoopProxy) -> anyhow::Result<Self> {
        // A build outside a bundle has no window to open.
        let app = current_bundle()
            .map(|bundle| bundle.join(NATIVE_APP))
            .filter(|app| app.is_dir())
            .ok_or_else(|| anyhow::anyhow!("no {NATIVE_APP} beside this executable"))?;

        let dir = directories::host_sockets_dir()?;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let socket = dir.join(format!("settings-{}.sock", std::process::id()));
        std::fs::remove_file(&socket).ok();
        let listener = UnixListener::bind(&socket)?;

        let mut launcher = match launcher_command(&app, &socket).spawn() {
            Ok(launcher) => launcher,
            Err(err) => {
                std::fs::remove_file(&socket).ok();
                return Err(err.into());
            },
        };
        tokio::spawn(async move {
            match launcher.wait().await {
                Ok(status) if status.success() => {},
                Ok(status) => warn!(%status, "The Settings process launcher failed"),
                Err(err) => warn!(%err, "Failed to wait for the Settings process launcher"),
            }
        });

        let (commands, inbox) = mpsc::unbounded_channel();
        let (events, session_inbox) = mpsc::unbounded_channel();
        let session = (events.clone(), session_inbox);
        tokio::spawn(serve(listener, socket, inbox, session, proxy));
        Ok(Self { commands, events })
    }

    /// Something the window shows has changed.
    pub(crate) fn notify(&self, event: SessionEvent) {
        self.events.send(event).ok();
    }

    /// Hands `message` back once the process has gone, for the caller to start
    /// another.
    pub(crate) fn send(&self, message: HostMessage) -> Result<(), HostMessage> {
        self.commands.send(message).map_err(|err| err.0)
    }
}

/// The `.app` that holds the executable at `exe`, whatever it is called.
///
/// `fastab_util::app_bundle_path_opt` only knows a bundle named `Fastab.app`.
/// A renamed copy has the Settings app all the same.
fn enclosing_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && bundle.extension()? == "app")
        .then(|| bundle.to_path_buf())
}

fn current_bundle() -> Option<PathBuf> {
    fastab_util::app_bundle_path_opt().or_else(|| {
        fastab_util::current_exe_origin()
            .ok()
            .as_deref()
            .and_then(enclosing_bundle)
    })
}

fn launcher_command(app: &Path, socket: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("/usr/bin/open");
    command
        .arg("-n")
        .arg(app)
        .arg("--args")
        .arg(SETTINGS_WINDOW_FLAG)
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Both ends of a session's own channel: its tasks report through the first.
type SessionChannel = (
    mpsc::UnboundedSender<SessionEvent>,
    mpsc::UnboundedReceiver<SessionEvent>,
);

async fn serve(
    listener: UnixListener,
    socket: PathBuf,
    inbox: mpsc::UnboundedReceiver<HostMessage>,
    session: SessionChannel,
    proxy: EventLoopProxy,
) {
    let accepted = tokio::time::timeout(CONNECT_TIMEOUT, listener.accept()).await;
    // One process per listener, and nothing else ever needs the name.
    drop(listener);
    std::fs::remove_file(&socket).ok();
    match accepted {
        Ok(Ok((stream, _))) => serve_connection(stream, inbox, session, proxy).await,
        Ok(Err(err)) => warn!(%err, "Failed to accept the Settings process"),
        Err(_) => warn!("The Settings process did not connect"),
    }
}

async fn serve_connection(
    stream: AsyncUnixStream,
    mut inbox: mpsc::UnboundedReceiver<HostMessage>,
    (events, mut session_inbox): SessionChannel,
    proxy: EventLoopProxy,
) {
    let window_pid = stream
        .peer_cred()
        .ok()
        .and_then(|peer| peer.pid())
        .and_then(|pid| u32::try_from(pid).ok());
    let (reader, mut writer) = stream.into_split();
    let mut lines = AsyncBufReader::new(reader).lines();
    let send = |event| {
        proxy.send_event(event).ok();
    };
    // A `Show` written while the window closes reaches a process that is already
    // leaving, and nothing would open. It is repeated, but only after an earlier
    // one was answered: a process that dies before answering its first would
    // otherwise be restarted forever.
    let mut answered_before = false;
    let mut unanswered = None;

    let mut session = Session::start(proxy.clone(), events);
    let mut greeting = Some(Session::hello_line());
    let mut accessibility_poll = tokio::time::interval(ACCESSIBILITY_POLL);
    accessibility_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        // The window draws nothing before it has both, so they go first.
        if let Err(err) = write_session(&mut writer, &mut session, greeting.take(), window_pid).await {
            debug!(%err, "The Settings window stopped reading");
            break;
        }
        tokio::select! {
            message = inbox.recv() => {
                let Some(message) = message else {
                    // The desktop app dropped its handle; it wants nothing repeated.
                    unanswered = None;
                    break;
                };
                match &message {
                    HostMessage::Show { path } => {
                        session.on_show(path.as_deref());
                        unanswered = Some(path.clone());
                    },
                    HostMessage::Close => {},
                    HostMessage::RefreshPermissions => {
                        session.check_permissions();
                        continue;
                    },
                }
                if let Err(err) = writer.write_all(&encode(&message)).await {
                    debug!(%err, "The Settings process stopped reading");
                    break;
                }
            },
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                match serde_json::from_str(&line) {
                    Ok(HelperMessage::Shown) => {
                        answered_before = true;
                        unanswered = None;
                    },
                    Ok(HelperMessage::Quit) => send(Event::ControlFlow(ControlFlow::Exit)),
                    Err(_) => match serde_json::from_str(&line) {
                        Ok(request) => session.handle(request),
                        Err(err) => warn!(%err, "Ignoring an unreadable request from the Settings window"),
                    },
                }
            },
            Some(event) = session_inbox.recv() => {
                session.on_event(event);
                // A burst of download progress is one state for the window.
                while let Ok(event) = session_inbox.try_recv() {
                    session.on_event(event);
                }
            },
            _ = accessibility_poll.tick() => session.poll_accessibility(),
        }
    }
    // Close the inbox first, so that the repeat starts a new process.
    drop(inbox);
    session.finish(session_inbox);
    if let Some(path) = unanswered.filter(|_| answered_before) {
        send(Event::WindowEvent {
            window_id: DASHBOARD_ID,
            window_event: show_event(path),
        });
    }
}

fn show_event(path: Option<String>) -> WindowEvent {
    match path {
        None => WindowEvent::Show,
        Some(path) => WindowEvent::Batch(vec![
            WindowEvent::NavigateRelative { path: Cow::Owned(path) },
            WindowEvent::Show,
        ]),
    }
}

/// Brings the window up to date with `session`.
async fn write_session(
    writer: &mut OwnedWriteHalf,
    session: &mut Session,
    greeting: Option<Vec<u8>>,
    window_pid: Option<u32>,
) -> std::io::Result<()> {
    if let Some(greeting) = greeting {
        writer.write_all(&greeting).await?;
    }
    if let Some(state) = session.changed_state_line() {
        writer.write_all(&state).await?;
    }
    // Only now, so the window says "installing" and refuses to close.
    if session.install_staged(window_pid) {
        if let Some(state) = session.changed_state_line() {
            writer.write_all(&state).await?;
        }
    }
    if session.take_raise_window() {
        writer.write_all(&encode(&HostMessage::Show { path: None })).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use tao::event_loop::ControlFlow;
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader as AsyncBufReader, Lines};
    use tokio::net::UnixStream as AsyncUnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::sync::mpsc;

    use super::{DASHBOARD_ID, Event, HostMessage, SettingsProcess, WindowEvent, encode, serve_connection, show_event};
    use crate::event_loop::EventLoopReceiver;

    /// The next event that is not a result of the session's own checks.
    async fn next_event(events: &EventLoopReceiver) -> Option<Event> {
        loop {
            match events.recv_async().await {
                Ok(Event::PermissionSnapshot(_) | Event::ReloadAccessibility) => {},
                Ok(event) => return Some(event),
                Err(_) => return None,
            }
        }
    }

    async fn expect_event(events: &EventLoopReceiver) -> Event {
        tokio::time::timeout(Duration::from_secs(5), next_event(events))
            .await
            .expect("an event arrives")
            .expect("the channel is open")
    }

    /// The channel disconnects once the served connection has ended, which also
    /// means nothing is coming.
    async fn assert_no_event(events: &EventLoopReceiver) {
        let event = tokio::time::timeout(Duration::from_millis(100), next_event(events)).await;
        assert!(!matches!(event, Ok(Some(_))), "unexpected event: {event:?}");
    }

    /// The far end of a served connection.
    struct Window {
        lines: Lines<AsyncBufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
    }

    impl Window {
        async fn next(&mut self) -> serde_json::Value {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("a line arrives")
                .unwrap()
                .expect("the connection is open");
            serde_json::from_str(&line).unwrap()
        }

        /// Reads past the greeting and the states, which the session's checks
        /// can change at any time.
        async fn expect(&mut self, expected: serde_json::Value) {
            loop {
                let message = self.next().await;
                if message.get("State").is_none() && message.get("Hello").is_none() {
                    assert_eq!(message, expected);
                    return;
                }
            }
        }
    }

    fn serve_with(before_connecting: &[HostMessage]) -> (SettingsProcess, EventLoopReceiver, Window) {
        let (proxy, app_events) = crate::event_loop::channel();
        let (ours, theirs) = AsyncUnixStream::pair().expect("socket pair");
        let (commands, inbox) = mpsc::unbounded_channel();
        let (events, session_inbox) = mpsc::unbounded_channel();
        let process = SettingsProcess {
            commands,
            events: events.clone(),
        };
        for message in before_connecting {
            process.send(message.clone()).unwrap();
        }
        tokio::spawn(serve_connection(ours, inbox, (events, session_inbox), proxy));
        let (reader, writer) = theirs.into_split();
        let window = Window {
            lines: AsyncBufReader::new(reader).lines(),
            writer,
        };
        (process, app_events, window)
    }

    async fn wait_until_gone(process: &SettingsProcess) {
        tokio::time::timeout(Duration::from_secs(5), process.commands.closed())
            .await
            .expect("the connection ended");
    }

    /// `scripts/settings-process-smoke.py` speaks this too.
    #[test]
    fn a_message_is_one_json_line_whatever_its_path_holds() {
        assert_eq!(
            encode(&HostMessage::Show {
                path: Some("/a\nb".into())
            }),
            b"{\"Show\":{\"path\":\"/a\\nb\"}}\n"
        );
        assert_eq!(
            encode(&HostMessage::Show { path: None }),
            b"{\"Show\":{\"path\":null}}\n"
        );
        assert_eq!(encode(&HostMessage::Close), b"\"Close\"\n");
    }

    #[test]
    fn a_show_is_repeated_as_the_event_that_asked_for_it() {
        assert!(matches!(show_event(None), WindowEvent::Show));
        let WindowEvent::Batch(events) = show_event(Some("/about".into())) else {
            panic!("a path navigates and then shows");
        };
        assert!(matches!(
            events.as_slice(),
            [WindowEvent::NavigateRelative { path }, WindowEvent::Show] if path == "/about"
        ));
    }

    #[test]
    fn a_renamed_bundle_is_still_opened_as_a_bundle() {
        use std::path::Path;

        let bundle = |exe: &str| super::enclosing_bundle(Path::new(exe));
        assert_eq!(
            bundle("/Applications/Fastab.app/Contents/MacOS/fastab"),
            Some(PathBuf::from("/Applications/Fastab.app"))
        );
        assert_eq!(
            bundle("/Users/me/Apps/Fastab 2.app/Contents/MacOS/fastab"),
            Some(PathBuf::from("/Users/me/Apps/Fastab 2.app"))
        );
        // A development build has no bundle to open.
        assert_eq!(bundle("/repo/target/debug/fastab"), None);
        assert_eq!(bundle("/repo/Contents/MacOS/fastab"), None);
        assert_eq!(bundle("/Fastab.app/Contents/Helpers/fastab"), None);
    }

    /// Opening Settings in the desktop app is what this module exists to stop:
    /// a window, or a main menu, costs it memory it never gets back.
    #[test]
    fn the_desktop_app_hosts_no_settings_window_and_no_menu() {
        let production = include_str!("gpui_host.rs")
            .split("#[cfg(all(test")
            .next()
            .expect("production source");
        for forbidden in ["open_settings_window", "setMainMenu", "set_menus"] {
            assert!(!production.contains(forbidden), "gpui_host.rs must not use {forbidden}");
        }
        assert!(production.contains("ActivationPolicy::Accessory"));
    }

    #[tokio::test]
    async fn the_window_is_greeted_and_given_the_state_before_it_is_shown() {
        let (_process, _events, mut window) = serve_with(&[HostMessage::Show { path: None }]);
        assert!(window.next().await["Hello"]["themes"].is_array());
        assert!(window.next().await["State"]["settings"].is_object());
        window.expect(serde_json::json!({ "Show": { "path": null } })).await;

        // A refused write is answered, so the window can take it back.
        window
            .writer
            .write_all(b"{\"Set\":{\"key\":\"not.a.setting\",\"value\":1}}\n")
            .await
            .unwrap();
        assert!(window.next().await["State"].is_object());
    }

    #[tokio::test]
    async fn quitting_from_the_window_quits_the_app() {
        let (_process, events, mut window) = serve_with(&[]);
        window.writer.write_all(b"not json\n\"Quit\"\n").await.unwrap();
        assert!(matches!(
            expect_event(&events).await,
            Event::ControlFlow(ControlFlow::Exit)
        ));
    }

    #[tokio::test]
    async fn messages_sent_before_it_connects_arrive_in_order() {
        let show = HostMessage::Show {
            path: Some("/about".into()),
        };
        let (_process, _events, mut window) = serve_with(&[show, HostMessage::RefreshPermissions, HostMessage::Close]);
        window.expect(serde_json::json!({ "Show": { "path": "/about" } })).await;
        // The refresh is the session's business, not the window's.
        window.expect(serde_json::json!("Close")).await;
    }

    #[tokio::test]
    async fn a_show_lost_to_a_closing_window_is_repeated_for_a_new_process() {
        let (process, events, mut window) = serve_with(&[HostMessage::Show { path: None }]);
        window.expect(serde_json::json!({ "Show": { "path": null } })).await;
        window.writer.write_all(b"\"Shown\"\n").await.unwrap();
        // Answered, so the next one is known to reach a working process. Give
        // the answer time to be read before sending.
        tokio::time::sleep(Duration::from_millis(50)).await;

        process
            .send(HostMessage::Show {
                path: Some("/about".into()),
            })
            .unwrap();
        window.expect(serde_json::json!({ "Show": { "path": "/about" } })).await;
        drop(window);

        wait_until_gone(&process).await;
        assert!(process.send(HostMessage::Close).is_err());
        let Event::WindowEvent {
            window_id,
            window_event,
        } = expect_event(&events).await
        else {
            panic!("the show is repeated");
        };
        assert!(window_id == DASHBOARD_ID);
        let WindowEvent::Batch(repeated) = window_event else {
            panic!("the repeat keeps its page");
        };
        assert!(matches!(
            repeated.as_slice(),
            [WindowEvent::NavigateRelative { path }, WindowEvent::Show] if path == "/about"
        ));
    }

    /// Otherwise a process that crashes on startup is restarted forever.
    #[tokio::test]
    async fn a_process_that_never_answered_is_not_started_again() {
        let (process, events, mut window) = serve_with(&[HostMessage::Show { path: None }]);
        window.expect(serde_json::json!({ "Show": { "path": null } })).await;
        drop(window);

        wait_until_gone(&process).await;
        assert_no_event(&events).await;
    }

    #[tokio::test]
    async fn a_window_closed_by_hand_opens_nothing_and_the_next_show_starts_over() {
        let (process, events, window) = serve_with(&[]);
        drop(window);

        wait_until_gone(&process).await;
        assert_no_event(&events).await;
        assert_eq!(
            process.send(HostMessage::Show { path: None }),
            Err(HostMessage::Show { path: None })
        );
    }
}
