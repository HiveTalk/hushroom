//! The composer: drafts, replies and edits, mentions, files and sending.

use super::*;

impl Application {
    /// How many files the message being sent in `room` carries, while their
    /// upload runs: the composer shows its "uploading" line for them, since
    /// the message itself only appears once everything is through.
    pub fn sending_files(&self, room: &str) -> usize {
        if !self.state.sending.contains(room) {
            return 0;
        }
        self.sent_files.get(room).map_or(0, Vec::len)
    }

    pub(super) fn edit_last(&mut self) -> Vec<Effect> {
        let last = self
            .state
            .messages
            .iter()
            .rev()
            .find(|message| message.own && message.can_edit && !message.deleted)
            .map(|message| message.item.clone());
        match last {
            Some(item) => self.dispatch(Action::Edit(item)),
            None => vec![],
        }
    }

    pub(super) fn mention_query(&mut self, query: Option<(char, String)>) -> Vec<Effect> {
        self.state.mention_query = query;
        vec![]
    }

    pub(super) fn set_draft(&mut self, body: String) -> Vec<Effect> {
        match self.state.selected.clone() {
            Some(id) => self.set_draft_in(id, body),
            None => vec![],
        }
    }

    /// Changes the draft of a room.
    fn set_draft_in(&mut self, id: String, body: String) -> Vec<Effect> {
        if self
            .state
            .drafts
            .get(&id)
            .map_or(body.is_empty(), |draft| draft == &body)
        {
            return vec![];
        }
        self.state.drafts.insert(id.clone(), body.clone());
        if self.state.preview {
            vec![]
        } else {
            let typing = !body.trim().is_empty();
            vec![
                Effect::Backend(Command::Typing {
                    room: id.clone(),
                    typing,
                }),
                Effect::Backend(Command::SaveDraft { room: id, body }),
            ]
        }
    }

    pub(super) fn reply(&mut self, item: String) -> Vec<Effect> {
        let (Some(id), Some(message)) = (self.state.selected.clone(), self.state.message(&item))
        else {
            return vec![];
        };
        if !message.can_reply || !self.state.can_write_in(&id) {
            return vec![];
        }
        let reply = Compose::Reply {
            item,
            author: message.author.clone(),
            body: chat::plain_snippet(&crate::reference_text::shortened(&message.body)),
            ping: self.state.reply_ping,
        };
        self.state.compose.insert(id, reply);
        vec![]
    }

    /// Opens a message of this account's for editing in place, in a field of
    /// its own: the room's draft and any reply stay as they are.
    pub(super) fn begin_edit(&mut self, item: String) -> Vec<Effect> {
        let (Some(room), Some(message)) = (self.state.selected.clone(), self.state.message(&item))
        else {
            return vec![];
        };
        if !message.can_edit || !self.state.can_write_in(&room) {
            return vec![];
        }
        let text = mention::as_typed(&message.body, &message.mentions);
        self.state.edit = Some(Editing {
            room,
            item,
            original: text.clone(),
            text,
        });
        vec![]
    }

    pub(super) fn set_edit_text(&mut self, text: String) -> Vec<Effect> {
        if let Some(edit) = &mut self.state.edit {
            edit.text = text;
        }
        vec![]
    }

    /// Closes the edit, and the question about deleting its message if that
    /// was asked.
    pub(super) fn cancel_edit(&mut self) -> Vec<Effect> {
        if let Some(edit) = self.state.edit.take()
            && self.state.confirm_delete.as_ref() == Some(&edit.item)
        {
            self.state.confirm_delete = None;
        }
        vec![]
    }

    /// Saves the edit. Text that didn't change closes it without asking
    /// the backend; no text at all asks whether to delete the message, unless
    /// files stay on it, which an empty text may be left with.
    pub(super) fn save_edit(&mut self) -> Vec<Effect> {
        let Some(edit) = self.state.edit.clone() else {
            return vec![];
        };
        if self.state.sending.contains(&edit.room) || !self.state.can_write_in(&edit.room) {
            return vec![];
        }
        if edit.text.trim() == edit.original.trim() {
            self.state.edit = None;
            return vec![];
        }
        if edit.text.trim().is_empty()
            && !self
                .state
                .message(&edit.item)
                .is_some_and(|message| !message.attachments.is_empty())
        {
            return self.request_delete(edit.item);
        }
        let body = self.outgoing_body(&edit.text);
        if body.len() > chat::MAX_MESSAGE_BYTES {
            self.state.notice = Some("Keep messages under 16 KB.".into());
            return vec![];
        }
        if self.state.preview {
            self.update_sample(&edit.room, &edit.item, |message| {
                message.body = body.clone();
                message.formatted = has_markdown(&body);
                message.edited = true;
            });
            self.state.edit = None;
            return vec![];
        }
        self.state.sending.insert(edit.room.clone());
        self.state.notice = None;
        self.state.mention_query = None;
        vec![Effect::Backend(Command::Edit {
            room: edit.room,
            item: edit.item,
            body,
        })]
    }

    /// What a message carries on the wire for text as typed: links without
    /// tracking, and mentions as the network writes them.
    fn outgoing_body(&self, text: &str) -> String {
        let text = if self.state.strip_tracking {
            crate::links::without_tracking(text)
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        if self.state.preview {
            return text.into_owned();
        }
        mention::wire(&text, &self.state.mention_candidates())
    }

    pub(super) fn unstage(&mut self, index: usize) -> Vec<Effect> {
        match self.state.selected.clone() {
            Some(id) => self.unstage_in(id, index),
            None => vec![],
        }
    }

    /// Takes the file at `index` out of a room's next message.
    pub(super) fn unstage_in(&mut self, room: String, index: usize) -> Vec<Effect> {
        if let Some(staged) = self.state.staged.get_mut(&room)
            && index < staged.len()
        {
            staged.remove(index);
        }
        vec![]
    }

    pub(super) fn toggle_spoiler(&mut self, index: usize) -> Vec<Effect> {
        match self.state.selected.clone() {
            Some(id) => self.toggle_spoiler_in(id, index),
            None => vec![],
        }
    }

    /// Marks the file at `index` of a room's next message as a spoiler, or
    /// not, where the room has them.
    pub(super) fn toggle_spoiler_in(&mut self, room: String, index: usize) -> Vec<Effect> {
        let spoilers = self
            .state
            .rooms
            .iter()
            .find(|listed| listed.id == room)
            .is_some_and(|listed| listed.capabilities.spoilers);
        if spoilers
            && let Some(file) = self
                .state
                .staged
                .get_mut(&room)
                .and_then(|staged| staged.get_mut(index))
        {
            file.spoiler = !file.spoiler;
        }
        vec![]
    }

    pub(super) fn toggle_shrink_inline(&mut self, index: usize) -> Vec<Effect> {
        let Some(room) = self.state.selected.clone() else {
            return vec![];
        };
        if let Some(file) = self
            .state
            .staged
            .get_mut(&room)
            .and_then(|staged| staged.get_mut(index))
            && file.image
        {
            file.shrink_inline = !file.shrink_inline;
        }
        vec![]
    }

    pub(super) fn set_staged_caption(&mut self, index: usize, caption: String) -> Vec<Effect> {
        let Some(room) = self.state.selected.clone() else {
            return vec![];
        };
        if let Some(file) = self
            .state
            .staged
            .get_mut(&room)
            .and_then(|staged| staged.get_mut(index))
        {
            file.caption = caption;
        }
        vec![]
    }

    pub(super) fn send(&mut self) -> Vec<Effect> {
        match self.state.selected.clone() {
            Some(id) => self.send_in(id),
            None => vec![],
        }
    }

    /// Sends what the composer of a room on screen holds.
    fn send_in(&mut self, id: String) -> Vec<Effect> {
        if !self.state.can_send_in(&id) {
            return vec![];
        }
        let draft = self.state.drafts.get(&id).cloned().unwrap_or_default();
        let compose = self.state.compose.get(&id).cloned();
        let body = self.outgoing_body(&draft);
        if body.len() > chat::MAX_MESSAGE_BYTES {
            self.state.notice = Some("Keep messages under 16 KB.".into());
            return vec![];
        }
        if self.state.preview {
            let item = uuid::Uuid::new_v4().to_string();
            let messages = self.samples.entry(id.clone()).or_default();
            messages.push(Arc::new(ChatMessage {
                id: item.clone(),
                item,
                author: "You".into(),
                sender: "You".into(),
                formatted: has_markdown(&body),
                body,
                time: "Local preview".into(),
                own: true,
                reply: match compose {
                    Some(Compose::Reply {
                        item, author, body, ..
                    }) => Some(Reply {
                        author,
                        avatar: self
                            .state
                            .message(&item)
                            .and_then(|original| original.avatar.clone()),
                        color: self
                            .state
                            .message(&item)
                            .and_then(|original| original.color),
                        body,
                        item: Some(item),
                    }),
                    _ => None,
                },
                ..sample_actions()
            }));
            self.state.messages = Arc::new(messages.clone());
            self.state.drafts.remove(&id);
            self.state.compose.remove(&id);
            return vec![];
        }
        // Each file after the first full-size one carries its own caption, in
        // the form the network writes, as the draft does.
        let staged = self.state.staged.get(&id).map(Vec::as_slice).unwrap_or_default();
        let draft_captions = chat::draft_caption_index(staged);
        let captions: Vec<String> = staged
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let caption = file.caption.trim();
                if Some(index) == draft_captions || file.shrink_inline || caption.is_empty() {
                    String::new()
                } else {
                    self.outgoing_body(caption)
                }
            })
            .collect();
        if captions
            .iter()
            .any(|caption| caption.len() > chat::MAX_MESSAGE_BYTES)
        {
            self.state.notice = Some("Keep captions under 16 KB.".into());
            return vec![];
        }
        let files: Vec<chat::OutgoingFile> = staged
            .iter()
            .zip(captions)
            .map(|(file, caption)| chat::OutgoingFile {
                path: file.path.clone(),
                spoiler: file.spoiler,
                shrink_inline: file.shrink_inline,
                caption,
            })
            .collect();
        self.state.sending.insert(id.clone());
        self.state.notice = None;
        self.state.mention_query = None;
        self.sent_draft.insert(id.clone(), draft);
        self.sent_files
            .insert(id.clone(), files.iter().map(|file| file.path.clone()).collect());
        // A message goes after the newest, which show again for it.
        let mut effects = if self.state.selected.as_ref() == Some(&id) {
            self.jump_to_present()
        } else {
            vec![]
        };
        effects.push(Effect::Backend(Command::Send {
            room: id,
            body,
            options: chat::SendOptions {
                quiet_reply: matches!(compose, Some(Compose::Reply { ping: false, .. })),
            },
            reply: match compose {
                Some(Compose::Reply { item, .. }) => Some(item),
                _ => None,
            },
            files,
        }));
        effects
    }

    /// Adds files to the selected room's next message, saying why any can't go.
    pub(super) fn stage(&mut self, paths: Vec<PathBuf>) {
        // Checked here rather than with can_attach, which a full message also
        // turns off, so a paste that can't be added says why.
        if !self.state.can_write() || self.state.preview || paths.is_empty() {
            return;
        }
        if let Some(id) = self.state.selected.clone() {
            self.stage_in(id, paths);
        }
    }

    /// Adds files to a room's next message, up to as many and as large as
    /// it takes, saying why any can't go.
    fn stage_in(&mut self, id: String, paths: Vec<PathBuf>) {
        let Some(limit) = self
            .state
            .rooms
            .iter()
            .find(|room| room.id == id)
            .map(|room| room.upload_limit)
        else {
            return;
        };
        let staged = self.state.staged.entry(id).or_default();
        let mut problem = None;
        for path in paths {
            if staged.len() >= chat::MAX_FILES {
                problem = Some(format!(
                    "A message carries up to {} files.",
                    chat::MAX_FILES
                ));
                break;
            }
            match chat::Staged::read(path, limit) {
                Ok(file) => staged.push(file),
                Err(error) => problem = problem.or(Some(error)),
            }
        }
        self.state.notice = problem;
    }

    /// Leave reply mode.
    pub(super) fn finish_compose(&mut self, room: &str) {
        self.state.compose.remove(room);
    }
}

/// Preview messages render as Markdown when they contain its punctuation.
pub(crate) fn has_markdown(body: &str) -> bool {
    body.contains(['*', '_', '`', '~', '['])
}
