//! What Roles does with what's done to it: the role list's search and
//! order, the editor's tabs and fields, and what Discord's client does at
//! once, making, copying and deleting roles and giving them to members.

use super::*;
use crate::chat::{RoleDetail, RoleMember};

/// Something done on Roles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleInput {
    /// Filter the list by name.
    Search(String),
    /// Open a role in the editor, by id, or go back to the list.
    Open(Option<String>),
    Tab(RoleTab),
    Name(String),
    /// One of Discord's colours, or its default for none, or any other.
    Color(u32),
    /// A Unicode emoji for the role's icon, in a picture's place.
    Emoji(String),
    Hoist,
    Mentionable,
    /// Flip a permission, by its bit.
    Permission(u64),
    ClearPermissions,
    PermissionSearch(String),
    /// Move a role to a place in the list, 0 the top.
    Move {
        role: String,
        to: usize,
    },
    Create,
    Duplicate(String),
    /// Ask before deleting a role.
    Delete(String),
    /// Ask before taking the open role from a member.
    RemoveMember(String),
    /// Answer what Roles asked.
    Confirm,
    Cancel,
    MemberSearch(String),
    /// Open Add Members, search in it, pick or unpick someone, add those
    /// picked, or close it.
    AddMembers,
    FindCandidates(String),
    Pick(String),
    AddPicked,
    CloseAdding,
}

impl Application {
    /// What this account may do on a server's Roles.
    pub fn role_rules(&self, server: &str) -> RoleRules {
        let _ = server;
        RoleRules {
            // Nothing is this account's to change without Discord.
            top: i64::MIN,
            ..Default::default()
        }
    }

    /// The members holding a role, as Discord sent them, and how many hold
    /// it, once a change to them makes it differ.
    pub(crate) fn role_holders(
        &mut self,
        server: String,
        role: String,
        result: Result<Vec<RoleMember>, String>,
        count: Option<u64>,
    ) {
        let Some(Page::Roles(page)) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.server == server)
            .and_then(|settings| settings.page.as_mut())
        else {
            return;
        };
        if let Some(count) = count
            && let Some(known) = page
                .original
                .roles
                .iter_mut()
                .find(|known| known.id == role)
        {
            known.members = count;
        }
        if let Some(draft) = page.open.as_mut().filter(|draft| draft.id == role) {
            draft.members = Some(result);
        }
    }

    /// Members Add Members found for its search, without those who hold
    /// the role already.
    pub(crate) fn role_candidates(
        &mut self,
        server: String,
        query: String,
        found: Vec<RoleMember>,
    ) {
        let Some(Page::Roles(page)) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.server == server)
            .and_then(|settings| settings.page.as_mut())
        else {
            return;
        };
        let holding: Vec<String> = match &page.open {
            Some(RoleDraft {
                members: Some(Ok(members)),
                ..
            }) => members.iter().map(|member| member.id.clone()).collect(),
            _ => vec![],
        };
        if let Some(adding) = page.adding.as_mut().filter(|adding| adding.query == query) {
            adding.found = found
                .into_iter()
                .filter(|member| !holding.contains(&member.id))
                .collect();
        }
    }

    /// A role made, changed or deleted elsewhere, or by this account,
    /// reaching an open Roles, even while Discord takes a change: one that
    /// fails leaves the page as Discord now has it.
    pub(crate) fn server_role_changed(
        &mut self,
        server: String,
        role: Option<RoleDetail>,
        gone: Option<String>,
    ) {
        let Some(Page::Roles(page)) = self
            .state
            .server_settings
            .as_mut()
            .filter(|settings| settings.server == server)
            .and_then(|settings| settings.page.as_mut())
        else {
            return;
        };
        if let Some(role) = role {
            page.follow(role);
        }
        if let Some(gone) = gone {
            page.forget(&gone);
        }
    }
}
