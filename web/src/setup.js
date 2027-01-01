// The window for choosing which AI the `ai` command uses.
import { chromeModel, claudeKey, downloadModel, prefer, provider, setClaudeKey } from "./ai.js";

const html = `<form method="dialog">
<h2>Choose an AI</h2>
<p>The <b>ai</b> command in the console changes your sheet for you. Everything else works without it.</p>
<section>
  <label><input type="radio" name="ai" value="chrome"> Chrome's built-in model</label>
  <p>Free and private: it runs on this computer and nothing is sent anywhere. Best for simple changes.</p>
  <p class="state" id="ai-chrome"></p>
  <button type="button" id="ai-get">Download the model</button>
</section>
<section>
  <label><input type="radio" name="ai" value="claude"> Claude</label>
  <p>Much more capable. Needs your own <a href="https://platform.claude.com/settings/keys" target="_blank" rel="noopener">Claude API key</a>, and Anthropic bills you for what you use. The cells and console lines it reads are sent to Anthropic.</p>
  <div class="row"><input type="password" id="ai-key" autocomplete="off" spellcheck="false" aria-label="Claude API key" placeholder="sk-ant-..."><button type="button" id="ai-save">Save</button><button type="button" id="ai-forget">Remove</button></div>
  <p class="state" id="ai-claude"></p>
  <p>The key is kept in this browser only and is not part of saved copies. Use one with a spending limit, and not on a shared computer.</p>
</section>
<div class="row end"><button value="close">Done</button></div>
</form>`;

let dialog = null, loading = null;

export async function setup() {
  if (!dialog) {
    dialog = document.createElement("dialog");
    dialog.id = "ai-setup";
    dialog.setAttribute("aria-label", "Choose an AI");
    dialog.innerHTML = html;
    document.body.append(dialog);
    const get = (id) => dialog.querySelector(`#${id}`);
    for (const r of dialog.querySelectorAll("[name=ai]")) r.onchange = () => prefer(r.value);
    get("ai-get").onclick = () => {
      loading = "Starting the download...";
      downloadModel((done) => { loading = `Downloading: ${Math.round(done * 100)}%`; draw(); })
        .then(() => { loading = null; prefer("chrome"); }, (e) => { loading = `The download failed: ${e.message}`; })
        .then(draw);
      draw();
    };
    const save = () => {
      const key = get("ai-key").value.trim();
      if (!key) return;
      if (!/^sk-ant-[\w-]+$/.test(key)) { get("ai-claude").textContent = "That does not look like a Claude API key. They start with sk-ant-"; return; }
      setClaudeKey(key);
      prefer("claude");
      get("ai-key").value = "";
      draw();
    };
    get("ai-save").onclick = save;
    get("ai-key").onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); save(); } };
    get("ai-forget").onclick = () => { setClaudeKey(""); draw(); };
  }
  await draw();
  if (!dialog.open) dialog.showModal();
}

async function draw() {
  const [state, use] = await Promise.all([chromeModel(), provider()]);
  const get = (id) => dialog.querySelector(`#${id}`), key = claudeKey();
  const radio = (v) => dialog.querySelector(`[value=${v}]`);
  radio("chrome").disabled = state !== "available";
  radio("claude").disabled = !key;
  for (const v of ["chrome", "claude"]) radio(v).checked = use === v;
  get("ai-chrome").textContent = loading ?? {
    available: "Ready.",
    downloadable: "It needs a one-time download of several gigabytes. Use a connection without a data limit.",
    downloading: "Chrome is downloading it.",
  }[state] ?? "Not available here. It needs a recent Chrome on a fairly powerful desktop computer.";
  get("ai-get").hidden = state !== "downloadable" || !!loading?.startsWith("Downloading") || !!loading?.startsWith("Starting");
  get("ai-claude").textContent = key ? `Ready, with the key ending in ${key.slice(-4)}.` : "";
  get("ai-forget").hidden = !key;
}
