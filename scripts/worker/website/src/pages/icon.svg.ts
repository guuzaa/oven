import icon from "../../../../../docs/logo/01-prompt.svg?raw";

export function GET() {
  return new Response(icon, { headers: { "Content-Type": "image/svg+xml" } });
}
