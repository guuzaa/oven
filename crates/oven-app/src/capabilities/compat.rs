//! Source compatibility for clients constructing a named tool directly.
//! The application itself resolves declarations through Lua, never this module.
use super::{
    lua::{LuaTool, present},
    services::Resources,
};
use async_trait::async_trait;
use oven_agent::{
    ModelCatalog, RoleSpec, SubagentSpawner, Tool, ToolCaps, ToolEffect, ToolOutcome, TurnContext,
};
use oven_proto::{AgentError, Question, ToolView};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::Duration,
};

/// Compatibility projection of the default Lua profile for API clients.
pub struct BuiltinTool {
    pub name: &'static str,
    pub make: Box<dyn Fn(PathBuf) -> Box<dyn Tool> + Send + Sync>,
}
pub static BUILTIN_TOOLS: LazyLock<Vec<BuiltinTool>> = LazyLock::new(|| {
    oven_lua::profile::load(true, "")
        .unwrap()
        .tools
        .iter()
        .filter_map(|item| {
            let (name, d) = oven_lua::bundled::DEFINITIONS.get_key_value(item)?;
            d.service.is_none().then(|| BuiltinTool {
                name,
                make: Box::new(move |root| Box::new(LuaTool::bundled(name, Resources::new(root)))),
            })
        })
        .collect()
});

macro_rules! forward {
    ($t:ident,$name:literal,$verb:literal) => {
        impl $t {
            pub const NAME: &'static str = $name;
            pub const VERB: &'static str = $verb;
            pub fn view_input(input: &Value) -> ToolView {
                present(Self::NAME, input, false)
            }
        }
        #[async_trait]
        impl Tool for $t {
            fn name(&self) -> &str {
                Self::NAME
            }
            fn description(&self) -> &str {
                self.inner().description()
            }
            fn schema(&self) -> Arc<Value> {
                self.inner().schema()
            }
            fn view(&self, args: &Value) -> ToolView {
                self.inner().view(args)
            }
            fn request_view(&self, args: &Value) -> ToolView {
                self.inner().request_view(args)
            }
            fn request_note(&self) -> Option<String> {
                self.inner().request_note()
            }
            fn caps(&self) -> ToolCaps {
                self.inner().caps()
            }
            fn allow_plugin_read(&self) -> bool {
                self.inner().allow_plugin_read()
            }
            fn approval_at_host(&self) -> bool {
                self.inner().approval_at_host()
            }
            fn effect(&self, args: &Value) -> Option<ToolEffect> {
                self.inner().effect(args)
            }
            async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
                self.inner().run(args, cx).await
            }
        }
    };
}
macro_rules! bound {
    ($t:ident,$name:literal,$verb:literal) => {
        pub struct $t(LuaTool);
        impl $t {
            fn inner(&self) -> &LuaTool {
                &self.0
            }
            fn bind(resources: Resources) -> Self {
                Self(LuaTool::bundled(Self::NAME, resources))
            }
        }
        forward!($t, $name, $verb);
    };
}
macro_rules! workspace {
    ($t:ident,$name:literal,$verb:literal) => {
        bound!($t, $name, $verb);
        impl $t {
            pub fn new(root: impl Into<PathBuf>) -> Self {
                Self::bind(Resources::new(root))
            }
        }
    };
}
workspace!(FileReadTool, "file_read", "Read");
workspace!(FileEditTool, "file_edit", "Edited");
workspace!(FileWriteTool, "file_write", "Wrote");
workspace!(GlobTool, "glob", "Found");
workspace!(GrepTool, "grep", "Searched");
workspace!(BashTool, "bash", "Ran");
impl BashTool {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.0.resources.timeout = Some(timeout);
        self
    }
}

macro_rules! unit {
    ($t:ident,$name:literal,$verb:literal) => {
        pub struct $t;
        impl $t {
            fn inner(&self) -> &LuaTool {
                static TOOL: LazyLock<LuaTool> =
                    LazyLock::new(|| LuaTool::bundled($name, Resources::new(".")));
                &TOOL
            }
        }
        forward!($t, $name, $verb);
    };
}
unit!(AnswerTool, "answer", "Asked");
unit!(TodoWriteTool, "todo_write", "todo_write");
impl AnswerTool {
    pub fn parse(input: &Value) -> Result<Question, String> {
        oven_lua::bundled::inspect(Self::NAME, "parse", input, false, &Value::Null)
    }
    pub fn reply_from_output(output: &str) -> Option<&str> {
        output.strip_prefix("the user answered: ")
    }
    pub fn was_skipped(output: &str) -> bool {
        output == "the user skipped the question without answering"
    }
}
bound!(WebFetchTool, "web_fetch", "Fetched");
impl WebFetchTool {
    pub fn new() -> Self {
        Self::bind(Resources::new("."))
    }
}
impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}
bound!(SkillReadTool, "skill_read", "skill_read");
impl SkillReadTool {
    pub fn new(sources: Arc<BTreeMap<String, PathBuf>>) -> Self {
        Self::bind(Resources {
            skills: Some(sources),
            ..Resources::new(".")
        })
    }
}
bound!(TaskTool, "task", "Agent");
impl TaskTool {
    pub fn new(spawner: Arc<dyn SubagentSpawner>, roles: Vec<RoleSpec>) -> Self {
        Self::bind(Resources::agents(spawner, roles))
    }
}
bound!(TaskOutputTool, "task_output", "Agent status");
impl TaskOutputTool {
    pub fn new(spawner: Arc<dyn SubagentSpawner>) -> Self {
        Self::bind(Resources::agents(spawner, vec![]))
    }
}
bound!(ListModelsTool, "list_models", "list_models");
impl ListModelsTool {
    pub fn new(catalog: Arc<dyn ModelCatalog>) -> Self {
        Self::bind(Resources {
            catalog: Some(catalog),
            ..Resources::new(".")
        })
    }
}
