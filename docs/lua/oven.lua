---@meta

---@class OvenScope
---@field id? integer
---@field state table<string, any>

---@class OvenContext
---@field session OvenScope
---@field agent OvenScope
---@field turn OvenScope
---@field index? integer One-based step number, absent in before_tool_call, before_turn and session_start.
---@field mode? string
---@field name? string
---@field args? table
---@field text? string
---@field final? boolean Only on after_step. True when before_finish is next.
---@field outcome? 'success'|'failed'|'rejected'|'cancelled' Only on after_tool_call.

---@class OvenCommand
---@field name string
---@field description? string
---@field run fun(ctx: OvenContext, args: string): { user_input: string, instructions?: string[] }

---@class OvenTool
---@field name string
---@field description string
---@field parameters table
---@field execute fun(args: table, ctx: OvenContext): any

---@class OvenHookResult
---@field action? 'continue'|'accept'|'abort'
---@field instruction? string
---@field tools? string[]
---@field prefer_tools? string[]
---@field block? boolean
---@field reason? string

---@class Oven
---@field null userdata
---@field skills table<string,string>
oven = {}

---@return any[]
function oven.array() end

---@param command OvenCommand
function oven.register_command(command) end

---@param tool OvenTool
function oven.register_tool(tool) end

---@param prompt { name: string, description?: string, template: string }
function oven.register_prompt(prompt) end

---@param hook 'session_start'|'before_turn'|'before_step'|'build_context'|'before_tool_call'|'after_tool_call'|'after_step'|'before_finish'
---@param callback fun(ctx: OvenContext): OvenHookResult?
function oven.on(hook, callback) end

---@param message string
function oven.notify(message) end

---@class OvenReadResult
---@field ok boolean
---@field output? string
---@field error? string

---Available in tool execution, after_tool_call, after_step and before_finish.
---@param name 'file_read'|'glob'|'grep'
---@param args table
---@return OvenReadResult
function oven.call_tool(name, args) end

---Storage is scoped to this workspace, runtime, source path and plugin ID.
oven.kv = {}

---@param key string
---@return any value nil for a missing key, oven.null for JSON null
function oven.kv.get(key) end

---@param key string
---@param value any
function oven.kv.set(key, value) end

---@param key string
function oven.kv.delete(key) end

---@param name string
---@param data any
function oven.emit(name, data) end

---Display a single workflow line for the current turn. Pass nil to clear it.
---@param text? string
function oven.status(text) end
