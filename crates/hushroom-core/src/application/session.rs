//! Signing out, and what a stopped backend leaves behind.

use super::*;

impl Application {
    pub(super) fn logout(&mut self) -> Vec<Effect> {
        if self.state.busy || !self.state.sending.is_empty() {
            return vec![];
        }
        if self.state.preview {
            self.reset();
            vec![]
        } else if self.state.account.is_some() {
            self.state.busy = true;
            self.state.notice = Some("Signing out...".into());
            vec![Effect::Backend(Command::Logout)]
        } else {
            vec![]
        }
    }

    /// Parks the signed-in account without signing it out, then resumes
    /// `next` — or the sign-in screen when `None` — once it has stopped.
    pub(super) fn park(&mut self, next: Option<String>) -> Vec<Effect> {
        if self.state.busy
            || !self.state.sending.is_empty()
            || self.state.preview
            || self.state.account.is_none()
        {
            return vec![];
        }
        self.switch_to = next;
        self.state.busy = true;
        self.state.notice = Some("Switching identities...".into());
        vec![Effect::Backend(Command::Park)]
    }

    /// Call when the backend could not accept an effect's command.
    pub fn backend_failed(&mut self, command: &Command) {
        match command {
            // A missing picture leaves an initial; it says nothing new.
            Command::Pictures(_) => {
                return;
            }
            Command::Voice(_) => {
                self.state.voice.error = Some("Voice is unavailable. Reconnect and retry.".into());
                return;
            }
            Command::Send { room, .. } | Command::Edit { room, .. } => {
                self.state.sending.remove(room);
            }
            Command::Earlier(room) => {
                if self.state.selected.as_ref() == Some(room) {
                    self.state.loading_history = false;
                    self.state.history_failed = true;
                }
            }
            Command::Logout => {
                self.state.busy = false;
            }
            Command::Park => {
                self.switch_to = None;
                self.state.busy = false;
            }
            _ => {}
        }
        self.state.online = false;
        self.state.notice = Some(STOPPED.into());
    }

    /// Call after the event stream closes. Error details from the last event survive.
    pub fn stopped(&mut self) {
        let was_busy = self.state.busy;
        self.state.busy = false;
        self.state.online = false;
        self.state.sending.clear();
        self.state.loading_history = false;
        // A switch that never happened is not inherited by a later sign-out.
        self.switch_to = None;
        // A zoomed picture's decode on its way won't answer now.
        self.sharp_loading = None;
        if self.state.account.is_some() && (self.state.notice.is_none() || was_busy) {
            self.state.notice = Some(STOPPED.into());
        }
    }

    pub(super) fn reset(&mut self) {
        let selection_version = self.state.selection_version.wrapping_add(1);
        let reset_version = self.state.reset_version.wrapping_add(1);
        let reaction_uses = std::mem::take(&mut self.reaction_uses);
        // Device-level choices survive an account change; what belonged to
        // the account — its pins among them — does not.
        let media = self.state.media;
        let strip_tracking = self.state.strip_tracking;
        let hide_nameplates = self.state.hide_nameplates;
        let skip_call_prompt = self.state.skip_call_prompt;
        let cosmetics = self.state.cosmetics;
        let window_unfocused = self.window_unfocused;
        *self = Self::default();
        self.reaction_uses = reaction_uses;
        self.state.media = media;
        self.state.strip_tracking = strip_tracking;
        self.state.hide_nameplates = hide_nameplates;
        self.state.skip_call_prompt = skip_call_prompt;
        self.state.cosmetics = cosmetics;
        self.window_unfocused = window_unfocused;
        self.state.selection_version = selection_version;
        self.state.reset_version = reset_version;
    }
}
