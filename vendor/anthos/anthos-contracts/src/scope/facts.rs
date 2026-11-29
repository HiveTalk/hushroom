use anthos_graph::{CodecError, WireCodec};

/// Typed, value-serialized cross-domain dispatch facts encoded via [`WireCodec`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainFact {
    /// `anthos.relay -> anthos.studio`: User `@agent` mention in a channel requesting agent work.
    AgentMention {
        room: String,
        author: String,
        prompt: String,
    },
    /// `anthos.studio -> anthos.relay`: Completed agent response posted back to the channel.
    AgentChannelReply {
        room: String,
        agent_handle: String,
        body: String,
    },
    /// `anthos.studio -> anthos.forge`: Staged unified diff proposed as a signed Pull Request.
    ProposeForgePatch {
        repo: String,
        branch: String,
        title: String,
        diff: String,
    },
    /// `anthos.studio -> anthos.mesh`: Offload model inference pass onto peer GPU compute.
    RouteMeshInference {
        model: String,
        peer_node: String,
        prompt_tokens: u32,
    },
    /// `anthos.forge -> anthos.relay`: Broadcast branch/PR merge event into its linked channel.
    ForgeMergeNotice {
        repo: String,
        pr_title: String,
        target_room: String,
    },
    /// `anthos.relay -> anthos.studio`: Prescribe or update a channel-bound agent with isolated memory & skills.
    PrescribeAgent {
        handle: String,
        title: String,
        bound_room: String,
        skills_csv: String,
    },
    /// `anthos.brain | anthos.relay -> anthos.mesh`: Store/index a signed Nostr event in local Mercury.
    PublishMercuryEvent {
        kind: u16,
        d_tag: String,
        title: String,
        content: String,
    },
    /// `anthos.studio | anthos.workflow -> anthos.workflow | anthos.studio`: Spawn an attenuated child swarm task.
    SpawnSwarmTask {
        parent_agent: String,
        swarm_role: String,
        model_id: String,
        attenuated_mask: u16,
        task: String,
    },
    /// `anthos.workflow | anthos.studio -> anthos.studio | anthos.workflow`: Push mailbox report from a child worker.
    SwarmReport {
        worker_handle: String,
        parent_agent: String,
        status: String,
        detail: String,
        tree_hash: String,
    },
}

impl DomainFact {
    pub fn summary(&self) -> String {
        match self {
            Self::AgentMention {
                room,
                author,
                prompt,
            } => format!("@{author} in #{room} -> \"{prompt}\""),
            Self::AgentChannelReply {
                room, agent_handle, ..
            } => format!("@{agent_handle} replied to #{room}"),
            Self::ProposeForgePatch {
                repo,
                branch,
                title,
                ..
            } => format!("PR [{repo}:{branch}] \"{title}\""),
            Self::RouteMeshInference {
                model,
                peer_node,
                prompt_tokens,
            } => format!("{model} -> {peer_node} ({prompt_tokens} tok)"),
            Self::ForgeMergeNotice {
                repo,
                pr_title,
                target_room,
            } => format!("Merged \"{pr_title}\" in {repo} -> #{target_room}"),
            Self::PrescribeAgent {
                handle,
                title,
                bound_room,
                ..
            } => format!("Prescribed @{handle} ({title}) in #{bound_room}"),
            Self::PublishMercuryEvent {
                kind, d_tag, title, ..
            } => format!("Mercury kind:{kind} [{d_tag}] \"{title}\""),
            Self::SpawnSwarmTask {
                parent_agent,
                swarm_role,
                model_id,
                attenuated_mask,
                ..
            } => format!(
                "Swarm @{parent_agent} -> {swarm_role} ({model_id}, mask:0x{attenuated_mask:03x})"
            ),
            Self::SwarmReport {
                worker_handle,
                parent_agent,
                status,
                detail,
                tree_hash,
            } => format!("@{worker_handle} -> @{parent_agent} [{status}@{tree_hash}]: {detail}"),
        }
    }
}

impl WireCodec for DomainFact {
    fn encode_to(&self, out: &mut Vec<u8>) {
        match self {
            Self::AgentMention {
                room,
                author,
                prompt,
            } => {
                1u8.encode_to(out);
                room.encode_to(out);
                author.encode_to(out);
                prompt.encode_to(out);
            }
            Self::AgentChannelReply {
                room,
                agent_handle,
                body,
            } => {
                2u8.encode_to(out);
                room.encode_to(out);
                agent_handle.encode_to(out);
                body.encode_to(out);
            }
            Self::ProposeForgePatch {
                repo,
                branch,
                title,
                diff,
            } => {
                3u8.encode_to(out);
                repo.encode_to(out);
                branch.encode_to(out);
                title.encode_to(out);
                diff.encode_to(out);
            }
            Self::RouteMeshInference {
                model,
                peer_node,
                prompt_tokens,
            } => {
                4u8.encode_to(out);
                model.encode_to(out);
                peer_node.encode_to(out);
                prompt_tokens.encode_to(out);
            }
            Self::ForgeMergeNotice {
                repo,
                pr_title,
                target_room,
            } => {
                5u8.encode_to(out);
                repo.encode_to(out);
                pr_title.encode_to(out);
                target_room.encode_to(out);
            }
            Self::PrescribeAgent {
                handle,
                title,
                bound_room,
                skills_csv,
            } => {
                6u8.encode_to(out);
                handle.encode_to(out);
                title.encode_to(out);
                bound_room.encode_to(out);
                skills_csv.encode_to(out);
            }
            Self::PublishMercuryEvent {
                kind,
                d_tag,
                title,
                content,
            } => {
                7u8.encode_to(out);
                kind.encode_to(out);
                d_tag.encode_to(out);
                title.encode_to(out);
                content.encode_to(out);
            }
            Self::SpawnSwarmTask {
                parent_agent,
                swarm_role,
                model_id,
                attenuated_mask,
                task,
            } => {
                8u8.encode_to(out);
                parent_agent.encode_to(out);
                swarm_role.encode_to(out);
                model_id.encode_to(out);
                attenuated_mask.encode_to(out);
                task.encode_to(out);
            }
            Self::SwarmReport {
                worker_handle,
                parent_agent,
                status,
                detail,
                tree_hash,
            } => {
                9u8.encode_to(out);
                worker_handle.encode_to(out);
                parent_agent.encode_to(out);
                status.encode_to(out);
                detail.encode_to(out);
                tree_hash.encode_to(out);
            }
        }
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        let tag = u8::decode_from(cursor)?;
        match tag {
            1 => Ok(Self::AgentMention {
                room: String::decode_from(cursor)?,
                author: String::decode_from(cursor)?,
                prompt: String::decode_from(cursor)?,
            }),
            2 => Ok(Self::AgentChannelReply {
                room: String::decode_from(cursor)?,
                agent_handle: String::decode_from(cursor)?,
                body: String::decode_from(cursor)?,
            }),
            3 => Ok(Self::ProposeForgePatch {
                repo: String::decode_from(cursor)?,
                branch: String::decode_from(cursor)?,
                title: String::decode_from(cursor)?,
                diff: String::decode_from(cursor)?,
            }),
            4 => Ok(Self::RouteMeshInference {
                model: String::decode_from(cursor)?,
                peer_node: String::decode_from(cursor)?,
                prompt_tokens: u32::decode_from(cursor)?,
            }),
            5 => Ok(Self::ForgeMergeNotice {
                repo: String::decode_from(cursor)?,
                pr_title: String::decode_from(cursor)?,
                target_room: String::decode_from(cursor)?,
            }),
            6 => Ok(Self::PrescribeAgent {
                handle: String::decode_from(cursor)?,
                title: String::decode_from(cursor)?,
                bound_room: String::decode_from(cursor)?,
                skills_csv: String::decode_from(cursor)?,
            }),
            7 => Ok(Self::PublishMercuryEvent {
                kind: u16::decode_from(cursor)?,
                d_tag: String::decode_from(cursor)?,
                title: String::decode_from(cursor)?,
                content: String::decode_from(cursor)?,
            }),
            8 => Ok(Self::SpawnSwarmTask {
                parent_agent: String::decode_from(cursor)?,
                swarm_role: String::decode_from(cursor)?,
                model_id: String::decode_from(cursor)?,
                attenuated_mask: u16::decode_from(cursor)?,
                task: String::decode_from(cursor)?,
            }),
            9 => Ok(Self::SwarmReport {
                worker_handle: String::decode_from(cursor)?,
                parent_agent: String::decode_from(cursor)?,
                status: String::decode_from(cursor)?,
                detail: String::decode_from(cursor)?,
                tree_hash: String::decode_from(cursor)?,
            }),
            other => Err(CodecError::InvalidTag(other)),
        }
    }
}
