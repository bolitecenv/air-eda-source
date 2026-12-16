// Desktop-only: exactly one stdio connection per process. Hosted runtime.ts
// does not export these hooks and must not share this state between users.
import { randomUUID } from "node:crypto";
import type { McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";

type Send = (path: string, init?: RequestInit) => Promise<Response>;
const token = randomUUID();
const configured = process.env.AIR_EDA_PROJECT_ID?.trim();
const name =
  process.env.AIR_EDA_AGENT_ID?.trim() || "Agent-" + token.slice(0, 8);
const id = z
  .string()
  .trim()
  .min(1)
  .refine((v) => ![".", ".."].includes(v) && !/[\\/]/.test(v));
const scope = z
  .object({
    nets: z.array(z.string().trim().min(1)).max(512).optional(),
    area: z.tuple([z.number(), z.number(), z.number(), z.number()]).optional(),
  })
  .strict();
let pinned = configured;
let active = false;
let binding = false;
let closed = false;
let pulse: NodeJS.Timeout | undefined;
let send: Send;

function route(project: string, action: string) {
  return (
    "/api/v1/projects/" + encodeURIComponent(project) + "/agents/" + action
  );
}

export function guardRequest(
  base: string,
  url: string,
  init?: RequestInit,
): RequestInit {
  const headers = new Headers(init?.headers);
  headers.set("x-air-mcp", "1");
  if (binding || closed)
    throw Error(
      "Agent assignment is changing or released. Reconnect before issuing new requests.",
    );
  if (pinned) {
    const parsed = new URL(url);
    const target = /^\/api\/v1\/projects\/([^/]+)(?:\/|$)/.exec(
      parsed.pathname,
    );
    if (
      parsed.origin !== new URL(base).origin ||
      !target ||
      decodeURIComponent(target[1]) !== pinned
    )
      throw Error(
        "Agent is pinned to project " +
          pinned +
          ". Global actions and other projects are unavailable.",
      );
    if (!active)
      throw Error(
        "Agent is not bound. Bind the assigned project or reconnect.",
      );
    headers.set("x-air-session", token);
  }
  return { ...init, headers };
}

async function request(action: string, body: unknown) {
  if (!pinned || (action !== "bind" && !active))
    throw Error("Call bind_agent_project first.");
  const res = await send(route(pinned, action), {
    method: "POST",
    headers: {
      "content-type": "application/json",
      "x-air-session": token,
      "x-air-eda-source": "ai",
    },
    signal: AbortSignal.timeout(action === "preview" ? 300000 : 30000),
    body: JSON.stringify(body),
  });
  if (!res.ok)
    throw Error(
      "Agent " +
        action +
        " HTTP " +
        res.status +
        " " +
        (await res.text()).slice(0, 500),
    );
  return res.status === 204 ? {} : res.json();
}

async function bind(
  project: string,
  agent: string,
  assignment: z.infer<typeof scope>,
) {
  if (binding || closed || (pinned && pinned !== project))
    throw Error("Project assignment fixed. Use a separate MCP connection.");
  binding = true;
  // A refused reservation must never silently restore unrestricted access.
  pinned = project;
  try {
    const reply = await request("bind", { agent, scope: assignment });
    active = true;
    pulse ??= setInterval(() => {
      void request("ping", {}).catch(() => {});
    }, 30000).unref();
    return reply;
  } finally {
    binding = false;
  }
}
async function release() {
  const reply = await request("release", {});
  clearInterval(pulse);
  active = false;
  closed = true;
  return reply;
}
export async function startSession(transport: Send) {
  send = transport;
  if (configured)
    await bind(
      id.parse(configured),
      name,
      scope.parse(JSON.parse(process.env.AIR_EDA_AGENT_SCOPE || "{}")),
    );
  process.stdin.once("end", () => {
    if (active) void release().catch(() => {});
  });
}
export function registerAgentTools(server: McpServer) {
  function register<S extends z.ZodRawShape>(
    key: string,
    description: string,
    fields: S,
    run: (input: z.output<z.ZodObject<S>>) => Promise<unknown>,
  ) {
    const inputSchema = z.object(fields).strict();
    server.registerTool(
      key,
      { description, inputSchema },
      async (args: unknown) => {
        try {
          const result = await run(inputSchema.parse(args));
          return {
            content: [{ type: "text" as const, text: JSON.stringify(result) }],
          };
        } catch (error) {
          return {
            isError: true,
            content: [{ type: "text" as const, text: String(error) }],
          };
        }
      },
    );
  }
  register(
    "bind_agent_project",
    "Reserve one local project per stdio connection. Empty scope is exclusive. For team routing use nets and/or area [left,top,right,bottom] in board units. Read air-eda-parallel-design.",
    {
      project_id: id,
      agent_id: z.string().trim().min(1).max(64).optional(),
      scope: scope.optional(),
    },
    (a) =>
      bind(
        a.project_id,
        process.env.AIR_EDA_AGENT_ID?.trim() || a.agent_id || name,
        a.scope ?? {},
      ),
  );
  register(
    "list_agent_sessions",
    "Local active assignments, recent operations and available search slots. Session labels are not credentials.",
    {},
    async () => {
      const res = await send("/api/v1/agent-sessions");
      if (!res.ok) throw Error("Cannot list agent sessions: " + res.status);
      return res.json();
    },
  );
  const check = (project: string) => {
    if (!active || project !== pinned)
      throw Error("Expected the assigned project.");
  };
  register(
    "preview_agent_changes",
    "On a scoped project, preview new straight add_trace and through add_via operations against the latest board. Review rebased proposals again before merging.",
    {
      project_id: id,
      base_revision: z.string().regex(/^\d+$/),
      operations: z.array(z.record(z.string(), z.unknown())).min(1).max(1024),
    },
    ({ project_id, ...proposal }) => {
      check(project_id);
      return request("preview", proposal);
    },
  );
  register(
    "merge_agent_changes",
    "Apply your latest safe preview only. On conflict preview again and review the new result.",
    {
      project_id: id,
      candidate_id: z.string().min(1),
    },
    ({ project_id, ...merge }) => {
      check(project_id);
      return request("merge", merge);
    },
  );
  register(
    "release_agent_project",
    "Release your assignment after jobs finish. Ends this connection's design work. Reconnect for a new assignment.",
    { project_id: id },
    ({ project_id }) => {
      check(project_id);
      return release();
    },
  );
}
