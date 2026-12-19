// Only pass site pages here. Worker endpoints and static assets stay at the root.
export function localPath(prefix: string | undefined, path: string) {
  if (!prefix || !path.startsWith("/")) return path;
  return "/" + prefix + path.replace(/^\/(?=#|$)/, "");
}
