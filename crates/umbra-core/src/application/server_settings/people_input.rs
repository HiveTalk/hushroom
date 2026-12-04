//! What's done on Members and Invites, and what Discord answers.

use super::*;
use crate::chat::{InvitesAction, MembersQuery};

impl Application {

    /// Members searches again, as after one of them changed.
    pub(in crate::application) fn members_again(&mut self) -> Vec<Effect> {
        let Some((server, page)) = self.members_page(None) else {
            return vec![];
        };
        vec![members(server, page.again())]
    }

    /// The open Members, and its server's id, if it's `server`'s.
    fn members_page(&mut self, server: Option<&str>) -> Option<(String, &mut MembersPage)> {
        let settings = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| server.is_none_or(|server| settings.server == server))?;
        match settings.page.as_mut()? {
            Page::Members(page) => Some((settings.server.clone(), page)),
            _ => None,
        }
    }

    /// The open Invites, and its server's id, if it's `server`'s.
    fn invites_page(&mut self, server: Option<&str>) -> Option<(String, &mut InvitesPage)> {
        let settings = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| server.is_none_or(|server| settings.server == server))?;
        match settings.page.as_mut()? {
            Page::Invites(page) => Some((settings.server.clone(), page)),
            _ => None,
        }
    }

    /// Discord made an invite to `room`: an open Invites of its server
    /// lists it.
    pub(in crate::application) fn invites_after(&mut self, room: &str) -> Vec<Effect> {
        let server = self
            .state
            .servers
            .iter()
            .find(|server| server.channels.iter().any(|channel| channel == room))
            .map(|server| server.id.clone());
        let Some((server, _)) = server.and_then(|server| self.invites_page(Some(&server))) else {
            return vec![];
        };
        vec![invites(server, InvitesAction::Reload)]
    }

}

fn members(server: String, query: MembersQuery) -> Effect {
    Effect::Backend(Command::Discord(DiscordCommand::Members { server, query }))
}

fn invites(server: String, action: InvitesAction) -> Effect {
    Effect::Backend(Command::Discord(DiscordCommand::Invites { server, action }))
}
