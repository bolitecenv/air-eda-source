import { mkdir, readFile, writeFile } from "node:fs/promises";
// The desktop starts one stdio process per MCP connection.
const activities = new Map<string, string>();
export const connectionHint = "Open AIR-eda Desktop and copy its MCP settings again if the port changed.";
export function projectActivities() { return activities; }
export function localFiles() { return { mkdir, readFile, writeFile }; }
export function fetchApi(_base: string, url: string, init?: RequestInit): Promise<Response> {
  return fetch(url, { ...init, redirect: 'error' });
}
