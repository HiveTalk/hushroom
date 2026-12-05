//! Chat and voice task ownership shared by native UI adapters.

use std::{path::PathBuf, sync::Arc};

use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::{
    chat::{self, Command, Event, Start},
    runtime::{BackgroundRuntime, BackgroundTask},
};

/// Keep this handle for the signed-in client's lifetime, independently of the
/// selected conversation. Drop it on the client thread to cancel network work.
/// Explicit logout is a command, so the session is revoked only after voice and
/// sync have stopped successfully.
pub struct Backend {
    commands: UnboundedSender<Command>,
    _actor: BackgroundTask<()>,
    // The actor must be cancelled before its runtime is released.
    _runtime: Arc<BackgroundRuntime>,
}

impl Backend {
    pub fn start(
        runtime: Arc<BackgroundRuntime>,
        root: PathBuf,
        start: Start,
    ) -> (Self, UnboundedReceiver<Event>) {
        let (commands, receiver) = mpsc::unbounded_channel();
        let (sender, events) = mpsc::unbounded_channel();
        let actor = runtime.spawn(chat::run(root, start, receiver, sender));
        (
            Self {
                commands,
                _actor: actor,
                _runtime: runtime,
            },
            events,
        )
    }

    /// Start the backend with an overridden Cordn transport (used by integration tests).
    #[cfg(feature = "cordn")]
    pub fn start_with_cordn_transport(
        runtime: Arc<BackgroundRuntime>,
        root: PathBuf,
        start: Start,
        transport: hushroom_cordn::runtime::TransportOverride,
    ) -> (Self, UnboundedReceiver<Event>) {
        let (commands, receiver) = mpsc::unbounded_channel();
        let (sender, events) = mpsc::unbounded_channel();
        let actor = runtime.spawn(chat::run_with_cordn_transport(
            root,
            start,
            receiver,
            sender,
            transport,
        ));
        (
            Self {
                commands,
                _actor: actor,
                _runtime: runtime,
            },
            events,
        )
    }

    /// Create an in-memory command sink without starting a network actor (for UI tests).
    pub fn channel(runtime: Arc<BackgroundRuntime>) -> (Self, UnboundedReceiver<Command>) {
        let (commands, receiver) = mpsc::unbounded_channel();
        let actor = runtime.spawn(std::future::pending::<()>());
        (
            Self {
                commands,
                _actor: actor,
                _runtime: runtime,
            },
            receiver,
        )
    }

    /// Return the command on failure so the application can clear pending state.
    pub fn send(&self, command: Command) -> Result<(), Command> {
        self.commands.send(command).map_err(|error| error.0)
    }
}

