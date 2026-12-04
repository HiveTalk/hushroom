//! The prompt Discord's client shows when Discord holds a request back for
//! two-factor authentication: Discord offers its methods, the person
//! confirms with one, and the request goes again. Several requests held at
//! once each get a prompt, one after another. See "Two-factor
//! authentication" in docs/discord/server-settings.md.

use super::*;
use crate::chat::MfaMethod;

/// A prompt for a request Discord holds back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MfaPrompt {
    /// The prompt's id, as the Discord service knows it.
    pub id: u64,
    /// The methods Discord offers, in its order.
    pub methods: Vec<MfaMethod>,
    /// The method being used; none while choosing another, as Discord's
    /// "Verify with something else" lists them.
    pub method: Option<MfaMethod>,
    /// The code, password or backup code as written.
    pub code: String,
    /// Where Discord texted a code, once it did.
    pub phone: Option<String>,
    /// Waiting for Discord to take the confirmation.
    pub busy: bool,
    pub error: Option<String>,
    /// A backup code was chosen past Discord's warning, "Slow down! Are you
    /// sure?", which shows first each time it's chosen.
    pub warned: bool,
}

impl MfaPrompt {
    /// Whether Discord's warning before a backup code shows.
    pub fn warning(&self) -> bool {
        self.method == Some(MfaMethod::Backup) && !self.warned
    }

    /// The methods Umbra can confirm with: all but a passkey, which needs
    /// Discord's app.
    pub fn usable(&self) -> impl Iterator<Item = MfaMethod> + '_ {
        self.methods
            .iter()
            .copied()
            .filter(|method| *method != MfaMethod::Passkey)
    }

    /// The code as Discord takes it: a backup code without its dashes, the
    /// rest as written without spaces at its ends.
    pub fn answer(&self) -> String {
        match self.method {
            Some(MfaMethod::Backup) => self.code.trim().replace('-', ""),
            Some(MfaMethod::Password) => self.code.clone(),
            _ => self.code.trim().replace(' ', ""),
        }
    }

    /// Whether the code is one Discord could take, as Discord's client
    /// checks before sending: six digits from an app or a text, eight to
    /// eleven characters of a backup code, any password.
    pub fn ready(&self) -> bool {
        let answer = self.answer();
        !self.busy
            && match self.method {
                Some(MfaMethod::App | MfaMethod::Sms) => {
                    answer.len() == 6 && answer.bytes().all(|byte| byte.is_ascii_digit())
                }
                Some(MfaMethod::Backup) => (8..=11).contains(&answer.chars().count()),
                Some(MfaMethod::Password) => !answer.is_empty(),
                Some(MfaMethod::Passkey) | None => false,
            }
    }
}

impl Application {
    /// The prompt showing: the first of those waiting.
    pub fn mfa_prompt(&self) -> Option<&MfaPrompt> {
        self.state.mfa.first()
    }

}
