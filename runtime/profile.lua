local result = { tools = {}, modes = {}, agents = {}, prompt = {}, bindings = {} }
local function register(entries, spec)
    for i, old in ipairs(entries) do
        if old.name == spec.name then entries[i] = spec; return end
    end
    entries[#entries + 1] = spec
end
local renders, executors = {}, {}
local aliases = direct_bindings
direct_bindings = nil
local declarations = {
    set_commands = function(names) result.commands = names end,
    set_tools = function(names) result.tools = names end,
    register_mode = function(spec) register(result.modes, spec) end,
    register_agent = function(spec) register(result.agents, spec) end,
    set_prompt = function(spec) result.prompt = spec end,
    checklist = function(spec) result.checklist = spec end,
    register_tool = function(spec)
        local binding = {}
        for key, value in pairs(spec) do
            if key ~= "render" then binding[key] = value end
        end
        if spec.render ~= nil then
            assert(type(spec.render) == "function", "expected a render function")
        end
        local direct = aliases[spec.execute]
        executors[spec.name] = nil
        if direct then
            binding.execute = direct
        elseif type(spec.execute) == "function" then
            assert(spec.render == nil, "a custom executor returns its own text")
            binding.execute = "script"
            executors[spec.name] = spec.execute
        end
        renders[spec.name] = spec.render
        binding.custom_render = spec.render ~= nil
        register(result.bindings, binding)
    end,
}
for k,v in pairs(declarations) do oven[k] = v end
return result, renders, executors
