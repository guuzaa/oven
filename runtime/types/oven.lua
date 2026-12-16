---@meta

-- API superset for LuaLS. Availability depends on the execution environment
-- and grants. See docs/runtime.md and docs/plugins.md before using an operation.

---@alias OvenOperation
---| "fs.read"
---| "fs.stat"
---| "fs.list"
---| "fs.snapshot"
---| "fs.write"
---| "search.glob"
---| "search.grep"
---| "process.run"
---| "http.get"
---| "text.batch"
---| "skills.read"
---| "memory.list"
---| "memory.read"
---| "memory.search"
---| "models.list"
---| "agent.reports"
---| "ui.ask"
---| "todo.replace"
---| "memory.put"
---| "memory.forget"
---| "agent.spawn"

---@alias OvenScope "workspace"|"user"
---@alias OvenHook "session_start"|"before_turn"|"build_context"|"before_tool_call"|"after_tool_call"|"before_step"|"after_step"|"before_finish"

---@class OvenState
---@field id integer|string
---@field state table

---@class OvenContext
---@field mode? string
---@field turn? OvenState
---@field session? OvenState
---@field agent? OvenState
---@field name? string
---@field args? table
---@field text? string
---@field index? integer
---@field final? boolean Only on after_step. True when before_finish is next.
---@field outcome? "success"|"failed"|"rejected"|"cancelled" Only on after_tool_call.
---@field roles? OvenRole[]
---@field timeout_ms? integer

---@class OvenTool
---@field exposure? "inline"|"auto"|"deferred"
---@field keywords? string[]
---@field name string
---@field description? string
---@field parameters? table
---@field operations? OvenOperation[]
---@field execute function|string
---@field render? fun(result:any):string
---@field view? fun(args:table, preview:boolean):table
---@field exclusive? boolean
---@field driver_only? boolean
---@field plan_only? boolean
---@field [string] any

---@class OvenRole
---@field name string
---@field description string
---@field read_only boolean
---@field instructions string
---@field tools? string[]

---@class OvenRead
---@field allow_partial? boolean For fs.read only. Return a prefix on overflow.
---@field path? string
---@field offset? integer
---@field limit? integer

---@class OvenSearch
---@field pattern? string
---@field path? string
---@field include? string
---@field case_insensitive? boolean
---@field limit? integer
---@field line_bytes? integer

---@class OvenMemoryQuery
---@field scope? OvenScope
---@field path? string
---@field offset? integer
---@field limit? integer
---@field id? string
---@field query? string
---@field tags? string[]
---@field status? string
---@field kind? string

---@class OvenNote
---@field kind string
---@field description string
---@field body string
---@field related string[]
---@field tags? string[]|userdata
---@field [string] any

---@class OvenFS
---@field read fun(path:string|OvenRead, options?:OvenRead):{path:string,offset:integer,lines:string[],truncated:boolean?}
---@field stat fun(path:string|table):{bytes:integer,is_file:boolean,is_dir:boolean}
---@field list fun(path:string|OvenRead, options?:OvenRead):string[]
---@field snapshot fun(path:string|table):{path:string,version:string,content:string}
---@field write fun(path:string|table, data?:string|{content:string,expected_version?:string}):{path:string,bytes:integer}
---@field edit string Direct profile binding only

---@class OvenSearchAPI
---@field glob fun(pattern:string|OvenSearch, options?:OvenSearch):{matches:string[],limit:integer}
---@field grep fun(pattern:string|OvenSearch, options?:OvenSearch):{matches:{path:string,line:integer,text:string}[],limit:integer}

---@class OvenProcess
---@field run fun(command:string|table, options?:{timeout_ms?:integer,timeout_secs?:integer}):{code:integer,stdout:string,stderr:string}

---@class OvenHTTP
---@field get fun(url:string|table):{body:string,content_type:string}

---@class OvenText
---@field batch fun(request:{text:string,edit:table[]}):{text:string,lines:integer[]}|userdata

---@class OvenMemory
---@field list fun(scope:OvenScope|OvenMemoryQuery, options?:OvenMemoryQuery):{entries:table[],next:integer|userdata}|userdata
---@field read fun(id:string|OvenMemoryQuery, options?:OvenMemoryQuery):OvenNote
---@field search fun(query:string|OvenMemoryQuery, options?:OvenMemoryQuery):{scope:OvenScope,id:string,kind:string,status:string,description:string,next:string|userdata}[]
---@field put fun(note:table):table Bundled only
---@field forget fun(request:table) Bundled only

---@class OvenSkills
---@field read fun(id:string|table):string
---@field [string] any

---@class OvenModels
---@field list fun(options?:table):{slug:string,context:integer,output:integer}[]

---@class OvenAgent
---@field reports fun(name?:string|table):{name:string,progress:string,report?:string}[]
---@field spawn fun(request:table):table Bundled only

---@class OvenUI
---@field ask fun(question:table):table Bundled only

---@class OvenTodo
---@field replace fun(request:table):table[] Bundled only

---@class OvenKV
---@field get fun(key:string):any
---@field set fun(key:string,value:any)
---@field delete fun(key:string)

---@class Oven
---@field fs OvenFS
---@field search OvenSearchAPI
---@field process OvenProcess
---@field http OvenHTTP
---@field text OvenText
---@field memory OvenMemory
---@field skills OvenSkills
---@field models OvenModels
---@field agent OvenAgent
---@field ui OvenUI
---@field todo OvenTodo
---@field kv OvenKV
---@field null userdata
---@field array fun():table
---@field is_array fun(value:table):boolean
---@field register_tool fun(spec:OvenTool)
---@field register_command fun(spec:{name:string,description?:string,run:fun(ctx:OvenContext,args:string):any})
---@field register_prompt fun(spec:{name:string,description?:string,template:string})
---@field on fun(hook:OvenHook, callback:fun(ctx:OvenContext):any)
---@field call_tool fun(name:string,args:table):{ok:boolean,output?:string,error?:string}
---@field emit fun(name:string,data:any)
---@field status fun(text?:string)
---@field notify fun(text:string)
---@field set_commands fun(names:string[])
---@field set_tools fun(names:string[])
---@field register_mode fun(mode:{name:string,instructions?:string,tools?:string[]})
---@field register_agent fun(role:OvenRole)
---@field set_prompt fun(prompt:{system?:string,main?:string,memory?:string,context?:boolean})
---@field checklist fun(policy:{mode:string,after:integer,dismiss_finished:boolean,show_changes:boolean,reminder?:string})
oven = {}
