//! Command-line control: the app answers `partimer start|stop|status|…` sent from a
//! terminal (see `partimer_core::control`). A command runs on the app's own session, exactly
//! like the matching button, and is broadcast like any other change.

use std::path::Path;

use chrono::Utc;
use partimer_core::control::endpoint::{InstanceLock, Server};
use partimer_core::control::{self as core_control, ErrorKind, Reply, Request, Source};
use tauri::{AppHandle, Manager};

use crate::{AppState, commands, lock, ticker, tray};

#[derive(Default)]
pub struct Control {
    /// Held for the whole run; without it the command line would think the app is closed.
    _instance: Option<InstanceLock>,
    server: Option<Server>,
}

impl Control {
    /// On exit: stop advertising the listener. The lock goes with the process.
    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            server.remove_endpoint();
        }
    }
}

/// Start answering commands. Without the instance lock there is no listener either: the
/// command line would then not know whom to ask.
pub fn start(app: &AppHandle, dir: &Path, instance: Option<InstanceLock>) {
    let Some(instance) = instance else { return };
    let handle = app.clone();
    let server = match Server::start(dir, move |req, source| answer(&handle, req, source)) {
        Ok(server) => Some(server),
        Err(e) => {
            eprintln!("partimer: command-line control is off: {e}");
            None
        }
    };
    let state = app.state::<AppState>();
    *lock(&state.control) = Control {
        _instance: Some(instance),
        server,
    };
}

/// Runs on the listener thread: lock, answer, unlock; then tell the windows and the tray, as
/// a button press does.
fn answer(app: &AppHandle, req: Request, source: Source) -> Reply {
    let Some(state) = app.try_state::<AppState>() else {
        return Reply::error(
            req.name(),
            ErrorKind::Unavailable,
            "app 正在啟動或結束，請稍後再試",
        );
    };
    let (reply, before, made) = {
        let mut session = lock(&state.session);
        // Starts and stops not yet taken by the ticker came from the panel or the tray.
        let before = session.take_timer_events();
        let reply = core_control::handle(&mut session, &req, Utc::now());
        (reply, before, session.take_timer_events())
    };
    if !before.is_empty() || !made.is_empty() {
        let hook = lock(&state.webhook);
        let mut deliveries = hook.on_timer_events(&before, Source::App.as_str());
        deliveries.extend(hook.on_timer_events(&made, source.as_str()));
        drop(hook);
        deliveries.into_iter().for_each(ticker::send_webhook);
    }
    if reply.changed {
        commands::changed(app);
        tray::refresh_menu(app);
    }
    reply
}
