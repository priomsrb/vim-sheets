// Stands in for Claude Code in tests/ui.mjs: reads the request, uses Quick Calc's MCP server as
// Claude would, and answers in the same format.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const args = process.argv.slice(2), after = (name) => args[args.indexOf(name) + 1];
const say = (o) => console.log(JSON.stringify(o));
const end = (result, more = {}) => { say({ type: "result", subtype: "success", is_error: false, result, ...more }); process.exit(more.is_error ? 1 : 0); };
// Ends with its launcher, as the real program does when it is stopped.
setInterval(() => { try { process.kill(process.ppid, 0); } catch { process.exit(); } }, 100);

let prompt = "";
for await (const part of process.stdin) prompt += part;
const request = prompt.split("Request: ").at(-1);
if (!args.includes("--restricted") || !args.includes("--strict-mcp-config") || after("--tools") !== "") end("The run is not restricted", { is_error: true });
if (request.includes("signed out")) end("Not logged in", { is_error: true, api_error: "no_credential" });

const s = JSON.parse(after("--mcp-config")).mcpServers["quick-calc"];
const server = spawn(s.command, s.args, { env: { ...process.env, ...s.env }, stdio: ["pipe", "pipe", "inherit"] });
const replies = createInterface({ input: server.stdout })[Symbol.asyncIterator]();
let id = 0;
async function call(method, params) {
  server.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }) + "\n");
  return JSON.parse((await replies.next()).value).result;
}
const run = (command) => {
  say({ type: "assistant", message: { content: [{ type: "tool_use", name: "mcp__quick-calc__run_command", input: { command } }] } });
  return call("tools/call", { name: "run_command", arguments: { command } });
};
await call("initialize", { protocolVersion: "2025-06-18", clientInfo: { name: "claude-code" } });

if (request.includes("alternate")) {
  await run("color A1:C1 blue\ncolor A2:C2 gray\ncolor A3:C3 blue");
  await run("color A4:C4 gray\ncolor A5:C5 blue");
  end("Colored rows 1 to 5 blue and gray.");
} else if (request.includes("slowly")) {
  await run("set H1 started");
  await new Promise((r) => setTimeout(r, 20000));
} else {
  const bad = await run("set H2 1\nset nowhere 2\nset H3 3");
  end(JSON.stringify({ bad: bad.isError, selected: /Selected: (.*)/.exec(prompt)[1], tab: /Tab: (.*)/.exec(prompt)[1], remembers: prompt.includes("alternate") }));
}
