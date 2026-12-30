/** Oven API 1. Only declared capabilities are present in external plugins. */
type OvenJson = null | boolean | string | number | OvenJson[] | { [k: string]: OvenJson };
type OvenInput = Record<string, OvenJson>;
type OvenResult<T> = T | Promise<T>;
interface OvenKv {
  get(key: string): Promise<OvenJson>;
  set(key: string, value: OvenJson): Promise<void>;
  delete(key: string): Promise<void>;
  /** Atomically add a safe integer (default 1) and return the new value. */
  increment(key: string, delta?: number): Promise<number>;
  keys(): Promise<string[]>;
  clear(): Promise<void>;
}
interface OvenScope {
  id?: string | number;
  state: Record<string, unknown>;
}
interface OvenContext {
  session: OvenScope;
  turn: OvenScope;
  agent: OvenScope;
  outcome?: string;
  [key: string]: unknown;
}
interface OvenRead {
  read(
    path: string | OvenInput,
    options?: OvenInput,
  ): Promise<{
    path: string;
    lines: string[];
    offset: number;
    truncated?: boolean;
  }>;
  stat(path: string | OvenInput): Promise<{ is_file: boolean; is_dir: boolean; bytes: number }>;
  list(path: string | OvenInput, options?: OvenInput): Promise<string[]>;
}
interface OvenSearch {
  glob(pattern: string | OvenInput, options?: OvenInput): Promise<{ matches: string[]; limit: number }>;
  grep(
    pattern: string | OvenInput,
    options?: OvenInput,
  ): Promise<{
    matches: { path: string; line: number; text: string }[];
    limit: number;
  }>;
}
interface OvenTool {
  /** Only expose this tool on turns started by this plugin's commands. */
  commandOnly?: boolean;
  name: string;
  description?: string;
  keywords?: string[];
  exposure?: "inline" | "auto" | "deferred";
  parameters: { type: "object"; [key: string]: OvenJson };
}
type OvenHook =
  | "session_start"
  | "before_turn"
  | "build_context"
  | "before_tool_call"
  | "after_tool_call"
  | "before_step"
  | "after_step"
  | "before_finish";
interface OvenPlugin {
  registerTool<T = OvenInput>(
    spec: OvenTool & {
      execute(args: T, ctx: OvenContext): OvenResult<OvenJson>;
    },
  ): void;
  registerPrompt(spec: { name: string; description?: string; template: string }): void;
  /** Return {type:"display", content} for local output without a model turn. */
  registerCommand(spec: {
    /** Opt in to a Desktop workbench panel for this command and its subcommands. */
    panel?: string;
    subcommands?: { name: string; description?: string }[];
    name: string;
    description?: string;
    run(ctx: OvenContext, args: string): OvenResult<OvenJson | void>;
  }): void;
  on(hook: OvenHook, fn: (ctx: OvenContext, args: OvenJson) => OvenResult<OvenJson | void>): void;
  notify(message: string): void;
  /** Show a single-line label or native progress above the composer during this turn.
   * Each line is at most 160 UTF-8 bytes. 0 <= current <= total, total > 0.
   * Pass null to clear. */
  status(message: string | { text: string; detail?: string; current: number; total: number } | null): Promise<void>;
  emit(event: string, data: OvenJson): Promise<void>;
  /** Available during tool execution, after_tool_call, after_step and before_finish. */
  callTool(name: string, args: OvenInput): Promise<{ ok: boolean; output?: string; error?: string }>;
  /** Workspace methods require kv. Cross-workspace methods require kv_global. */
  kv: OvenKv & { global: OvenKv };
  /** Read APIs require the matching capability and a read-enabled callback phase. */
  fs: OvenRead;
  search: OvenSearch;
  /** Markdown included in this directory package. */
  skills: Record<string, string>;
}
declare function require(name: string): unknown;
declare const oven: OvenPlugin;
