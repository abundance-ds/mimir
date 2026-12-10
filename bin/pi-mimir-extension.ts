import { CustomEditor, type ExtensionAPI } from "@mariozechner/pi-coding-agent";
import { Editor, SelectList, getKeybindings, truncateToWidth } from "@mariozechner/pi-tui";
import { Type } from "@sinclair/typebox";
import { registerGraphReferences, registerInstructionGraphReferences } from "./pi-mimir-graph.mjs";
import { createGraphEditorClass } from "./pi-mimir-graph-editor.mjs";
import { registerFileReferences } from "./pi-mimir-files.mjs";

const endpoint = process.env.MIMIR_MCP_URL || "http://127.0.0.1:17532/mcp";
const CORE_PI_TOOLS = new Set([
  "mimir_state",
  "mimir_reveal",
  "mimir_propose",
  "graph_get",
]);
const instruction = "Read mimir://graph/<id> links directly with mimir_graph_get using that id. Read conditional references only when their condition applies. Discover other tools with `mimir tools`.";
let protocolVersion: string | undefined;

async function request(
  method: string,
  params: Record<string, unknown>,
  signal?: AbortSignal,
  notification = false,
) {
  const timeout = AbortSignal.timeout(10_000);
  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      ...(protocolVersion ? { "mcp-protocol-version": protocolVersion } : {}),
    },
    body: JSON.stringify({
      jsonrpc: "2.0",
      ...(notification ? {} : {
        id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
      }),
      method,
      params,
    }),
    signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
  });
  if (!response.ok) throw new Error(`Mimir returned HTTP ${response.status}.`);
  if (notification) return undefined;
  const payload = await response.json();
  if (payload.error) throw new Error(payload.error.message || "Mimir tool request failed.");
  return payload.result;
}

export default function mimirTools(pi: ExtensionAPI) {
  const registered = new Set<string>();
  let connecting: Promise<void> | undefined;

  const callGraphTool = async (name: string, args: Record<string, unknown>, signal?: AbortSignal) => {
    signal?.throwIfAborted();
    await connect();
    signal?.throwIfAborted();
    const response = await request("tools/call", { name, arguments: args }, signal);
    if (response?.isError) {
      throw new Error(response.content?.[0]?.text || "Graph request failed.");
    }
    if (response?.structuredContent === undefined) throw new Error("Mimir returned no Graph data.");
    return response.structuredContent;
  };
  const GraphEditor = createGraphEditorClass({ CustomEditor, Editor, SelectList, getKeybindings, truncateToWidth });
  registerGraphReferences(pi, callGraphTool, (ctx, graph) => {
    let editor;
    ctx.ui.setEditorComponent((tui, theme, keybindings) => {
      editor = new GraphEditor(tui, theme, keybindings, graph);
      return editor;
    });
    return editor;
  });
  registerInstructionGraphReferences(pi, callGraphTool);
  registerFileReferences(pi);

  pi.on("before_agent_start", async (event) => {
    if (Array.isArray(event.systemPromptOptions?.promptGuidelines)) {
      if (!event.systemPromptOptions.promptGuidelines.includes(instruction)) {
        event.systemPromptOptions.promptGuidelines.push(instruction);
      }
      return;
    }
    return { systemPrompt: event.systemPrompt.includes(instruction)
      ? event.systemPrompt : `${event.systemPrompt}\n\n${instruction}` };
  });

  async function discover() {
    const listed = await request("tools/list", {});
    const definitions = (listed?.tools || []).filter(
      (tool: { name?: string }) => typeof tool?.name === "string" && CORE_PI_TOOLS.has(tool.name),
    );
    for (const definition of definitions) {
      if (!definition?.name) continue;
      const toolName = definition.name.startsWith("mimir_")
        ? definition.name
        : `mimir_${definition.name}`;
      if (registered.has(toolName)) continue;
      registered.add(toolName);
      pi.registerTool({
        name: toolName,
        label: `Mimir · ${definition.name.replace(/_/g, " ")}`,
        description: definition.description || `Call the Mimir ${definition.name} capability.`,
        parameters: Type.Unsafe(definition.inputSchema || {
          type: "object",
          properties: {},
          additionalProperties: true,
        }),
        async execute(_toolCallId, params, signal) {
          await connect();
          const response = await request("tools/call", {
            name: definition.name,
            arguments: params || {},
          }, signal);
          const text = response?.content?.[0]?.text
            || JSON.stringify(response?.structuredContent ?? null, null, 2);
          if (response?.isError) throw new Error(text);
          return {
            content: [{ type: "text", text }],
            details: response?.structuredContent ?? null,
          };
        },
      });
    }
  }

  async function connect() {
    if (connecting) return connecting;
    if (protocolVersion) return;
    connecting = (async () => {
      try {
        const initialized = await request("initialize", {
          protocolVersion: "2025-11-25",
          capabilities: {},
          clientInfo: { name: "mimir-pi", version: "0.1.0" },
        });
        protocolVersion = initialized?.protocolVersion;
        await request("notifications/initialized", {}, undefined, true);
      } catch (error) {
        protocolVersion = undefined;
        throw error;
      } finally {
        connecting = undefined;
      }
    })();
    return connecting;
  }

  pi.on("session_start", async (_event, ctx) => {
    try {
      await connect();
      await discover();
    } catch {
      const text = "Mimir tools are unavailable. The session can continue; use /mimir-refresh to reconnect.";
      if (ctx.hasUI) ctx.ui.notify(text, "warning");
      else console.error(text);
    }
  });

  pi.registerCommand("clear", {
    description: "Start a new session (same as /new).",
    async handler(_args, ctx) {
      await ctx.newSession();
    },
  });

  pi.registerCommand("mimir-refresh", {
    description: "Discover tools currently exposed by the attached Mimir workbench.",
    async handler(_args, ctx) {
      await connect();
      await discover();
      if (ctx.hasUI) ctx.ui.notify(`Mimir tools ready (${registered.size})`, "info");
    },
  });
}
