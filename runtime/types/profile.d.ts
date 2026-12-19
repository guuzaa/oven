/** Use this declaration separately for runtime.js in the user config. */
interface OvenProfile {
  setTools(names: string[]): void;
  setCommands(names: string[]): void;
  setPrompt(spec: { system?: string; main?: string; context?: boolean; memory?: string }): void;
  registerMode(spec: { name: string; instructions?: string; tools?: string[] }): void;
  registerAgent(spec: {
    name: string;
    description: string;
    read_only: boolean;
    instructions: string;
    tools?: string[];
  }): void;
  checklist(spec: {
    mode: string;
    after: number;
    show_changes: boolean;
    dismiss_finished: boolean;
    reminder?: string;
  }): void;
  registerTool(spec: {
    name: string;
    description?: string;
    keywords?: string[];
    exposure?: "inline" | "deferred" | "auto";
    operations?: string[];
    parameters?: Record<string, unknown>;
    execute: string | ((args: any, ctx: any) => any);
    render?: (data: any) => string | Promise<string>;
  }): void;
  fs: Record<"read" | "stat" | "list" | "snapshot" | "write", OvenOperation> & { edit: "file_edit" };
  search: Record<"grep" | "glob", OvenOperation>;
  process: { run: OvenOperation };
  memory: Record<"list" | "read" | "search", OvenOperation>;
  models: { list: OvenOperation };
  skills: { read: OvenOperation };
  agent: { reports: OvenOperation };
  http: { get: OvenOperation };
  text: { batch: OvenOperation };
}
type OvenOperation = (arg?: string | object, options?: string | object) => Promise<any>;
declare const oven: OvenProfile;
declare const prompts: Record<"system" | "main" | "plan" | "ask" | "memory", string>;
