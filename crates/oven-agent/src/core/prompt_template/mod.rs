mod instructions;
mod mode;
mod subagent;
mod system;
mod top_level;

pub use instructions::{InstructionDoc, InstructionScope, load_instructions};
pub use subagent::subagent_preamble;
pub use system::{MEMORY_PROMPT, compose_prompt, static_prompt, system_prompt};
pub use top_level::TOP_LEVEL_PROMPT;

pub(crate) use mode::compose_system;

pub(crate) use system::{append_section, env_block, ptc_system};
