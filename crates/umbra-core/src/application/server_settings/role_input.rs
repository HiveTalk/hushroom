//! What Roles does with what's done to it: the role list's search and
//! order, the editor's tabs and fields, and what Discord's client does at
//! once, making, copying and deleting roles and giving them to members.

use super::*;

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

}
