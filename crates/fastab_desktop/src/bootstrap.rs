//! Starts what the app needs before its UI loop: IPC, the file watcher, the
//! tray and the engine.

use std::sync::Arc;

use fastab_remote_ipc::figterm::FigtermState;
use tracing::error;

use crate::event::Event;
use crate::platform::{PlatformBoundEvent, PlatformState};
use crate::remote_ipc::RemoteHook;
use crate::tray::build_tray;
use crate::{EventLoopProxy, file_watcher, local_ipc};

/// Returns the closure that builds the UI host, and the way to send it events.
/// Starting the UI loop is left to `main`: this runs inside `block_on`, and the
/// UI loop must not (see `main.rs`).
pub async fn prepare(show_dashboard_after_normal_launch: bool) -> anyhow::Result<(crate::host::Setup, EventLoopProxy)> {
    let (proxy, event_rx) = crate::event_loop::channel();
    let figterm_state = Arc::new(FigtermState::default());
    let platform_state = Arc::new(PlatformState::new(proxy.clone()));

    platform_state
        .handle(PlatformBoundEvent::Initialize)
        .expect("Failed to initialize platform state");

    {
        let platform_state = platform_state.clone();
        let figterm_state = figterm_state.clone();
        let proxy = proxy.clone();
        tokio::spawn(async move {
            if let Err(err) = local_ipc::start_local_ipc(platform_state, figterm_state, proxy).await {
                error!("Unable to start local ipc: {:?}", err);
            }
        });
    }

    tokio::spawn(fastab_remote_ipc::remote::start_remote_ipc(
        fastab_util::directories::local_remote_socket_path().unwrap(),
        figterm_state.clone(),
        RemoteHook { proxy: proxy.clone() },
    ));

    file_watcher::setup_listeners(proxy.clone()).await;

    // Before the first menu exists: muda keeps the handler it has at the first
    // event, even when that is none.
    let menu_proxy = proxy.clone();
    muda::MenuEvent::set_event_handler(Some(move |event: muda::MenuEvent| {
        let _ = menu_proxy.send_event(Event::MenuClicked(event.id.0));
    }));
    let tray = build_tray().unwrap();
    let tray_visible = !fastab_settings::settings::get_bool_or("app.hideMenubarIcon", false);
    if let Err(err) = tray.set_visible(tray_visible) {
        error!(%err, "Failed to set tray visible");
    }

    let engine = crate::host::spawn_engine().expect("completion engine");
    let host_proxy = proxy.clone();
    let setup: crate::host::Setup = Box::new(move |cx| {
        let overlay = crate::overlay::OverlayController::start(
            cx,
            engine,
            host_proxy.clone(),
            figterm_state.clone(),
            platform_state.clone(),
        )?;
        let host = fastab_overlay::Entity::new(crate::host::DesktopHost {
            figterm_state,
            platform_state,
            show_dashboard_after_normal_launch,
            proxy: host_proxy,
            overlay,
            settings: None,
            completion_settings: crate::settings_refresh::CompletionSettings::capture(
                &fastab_settings::settings::Settings::new(),
            ),
            tray,
        });
        Ok((host, event_rx))
    });
    Ok((setup, proxy))
}
