//! # anthos-ui-ai
//!
//! Modular AI, Agentic, Generative & Multiplayer UI Kit built on [`anthos_core`],
//! [`anthos_primitives`], [`anthos_scroll`], [`anthos_syntax`], and [`anthos_ui`] with
//! strict 1:1 `shadcn/ui` v4 design tokens, concentric radii, and bounded flex layouts.

pub mod branch_navigator;
pub mod generation_grid;
pub mod inpaint_canvas;
pub mod mcp_server_list;
pub mod model_comparison;
pub mod permission_prompt;
pub mod presence_avatar_stack;
pub mod prompt_template;
pub mod remote_cursor;
pub mod token_cost;
pub mod voice_waveform;

pub use branch_navigator::*;
pub use generation_grid::*;
pub use inpaint_canvas::*;
pub use mcp_server_list::*;
pub use model_comparison::*;
pub use permission_prompt::*;
pub use presence_avatar_stack::*;
pub use prompt_template::*;
pub use remote_cursor::*;
pub use token_cost::*;
pub use voice_waveform::*;
