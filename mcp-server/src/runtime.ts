import {guardRequest,registerAgentTools,startSession} from "./agentSessions.js";
export {registerAgentTools};
export function startAgentSession(base:string) {
  return startSession((path,init)=>sendLocal(base,base+path,init));
}
import { readFileSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

// The desktop starts one stdio process per MCP connection.
const activities = new Map<string, string>();
export const connectionHint = "Open AIR-eda Desktop and copy its MCP settings again if the port changed.";
export function projectActivities() { return activities; }
export function localFiles() { return { mkdir, readFile, writeFile }; }

const LOOPBACK_ORIGIN = /^http:\/\/127\.0\.0\.1:\d+$/;
const LOOPBACK_BASE = /^http:\/\/(?:127\.0\.0\.1|localhost):\d+$/;

function defaultDesktopStatePath(): string {
  if (process.platform === "darwin") {
    return path.join(os.homedir(), "Library", "Application Support", "AIR-eda Desktop", "active-server.json");
  }
  if (process.platform === "win32") {
    const appData = process.env.APPDATA || path.join(os.homedir(), "AppData", "Roaming");
    return path.join(appData, "AIR-eda Desktop", "active-server.json");
  }
  const configHome = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), ".config");
  return path.join(configHome, "AIR-eda Desktop", "active-server.json");
}

function readLiveDesktopOrigin(statePath: string): string | null {
  try {
    const raw = JSON.parse(readFileSync(statePath, "utf8")) as { origin?: unknown; pid?: unknown };
    if (typeof raw.origin !== "string" || !LOOPBACK_ORIGIN.test(raw.origin)) return null;
    if (typeof raw.pid === "number" && Number.isInteger(raw.pid) && raw.pid > 0) {
      try {
        process.kill(raw.pid, 0);
      } catch (err) {
        if ((err as NodeJS.ErrnoException).code === "ESRCH") return null;
      }
    }
    return raw.origin;
  } catch {
    return null;
  }
}

export async function fetchApi(base: string, url: string, init?: RequestInit): Promise<Response> {
  return sendLocal(base,url,guardRequest(base,url,init));
}

async function sendLocal(base:string,url:string,init?:RequestInit) {
  const configuredState = process.env.AIR_EDA_DESKTOP_STATE?.trim();
  let targetUrl = url;
  if (configuredState && url.startsWith(base)) {
    const live = readLiveDesktopOrigin(configuredState);
    if (live) targetUrl = live + url.slice(base.length);
  }
  try {
    return await fetch(targetUrl, { ...init, redirect: "error" });
  } catch (err) {
    // Existing MCP configs written before AIR_EDA_DESKTOP_STATE existed still
    // self-heal automatically if AIR-eda Desktop restarted on a different port.
    if (!configuredState && url.startsWith(base) && LOOPBACK_BASE.test(base)) {
      const fallback = readLiveDesktopOrigin(defaultDesktopStatePath());
      if (fallback && fallback !== base) {
        return fetch(fallback + url.slice(base.length), { ...init, redirect: "error" });
      }
    }
    throw err;
  }
}
