import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";
import ts from "typescript";
import { load } from "./ts-loader.mjs";

const natives = await load("nativeSubagents");
const { NativeSubagents, codexTranscript, claudeTranscript } = natives;

const rpc = (method, threadId, params) => ({ method, params: { threadId, ...params } });
const item = (method, threadId, value) => rpc(method, threadId, { item: value });
const spawn = (id, receivers, extra = {}) => ({
  id, type: "collabAgentToolCall", tool: "spawnAgent", receiverThreadIds: receivers, ...extra,
});

test("Codex links a pending spawn to the child and isolates its lifecycle", () => {
  const subagents = new NativeSubagents("one");
  subagents.bind("parent");
  subagents.codex(item("item/started", "parent", spawn("s", [], { prompt: "Review settings" })));
  assert.equal(subagents.getSnapshot()[0].status, "starting");
  subagents.codex(rpc("turn/started", "worker", { turn: { id: "turn-one" } }));
  subagents.codex(item("item/started", "worker", { id: "tool", type: "commandExecution", command: "git status" }));
  subagents.codex(item("item/completed", "parent", spawn("s", ["worker"], { status: "completed" })));
  assert.equal(subagents.resolve("codex-call:s"), "worker");
  assert.deepEqual(subagents.getSnapshot().map(child => [child.id, child.status]), [["worker", "running"]]);
  subagents.codex(rpc("turn/completed", "parent", { turn: { id: "parent-turn", status: "completed" } }));
  assert.equal(subagents.getSnapshot()[0].status, "running");
  subagents.codex(rpc("turn/completed", "worker", { turn: { id: "turn-one", status: "failed" } }));
  assert.equal(subagents.getSnapshot()[0].status, "failed");
  assert.ok(subagents.getSnapshot()[0].entries.some(entry => entry.text === "git status"));
  subagents.codex(rpc("turn/started", "worker", { turn: { id: "turn-two" } }));
  subagents.codex(rpc("turn/completed", "worker", { turn: { id: "turn-one", status: "failed" } }));
  assert.equal(subagents.getSnapshot()[0].status, "running");
  subagents.disconnected();
  assert.equal(subagents.getSnapshot()[0].status, "unknown");
});

test("Codex recovers collab and subAgentActivity without claiming historical tasks are active", () => {
  const subagents = new NativeSubagents("history");
  subagents.bind("parent");
  subagents.codexHistory([{ id: "one", items: [
    spawn("s", ["worker"], { agentsStates: { worker: { status: "running" } } }),
    { type: "subAgentActivity", agentThreadId: "v2", agentPath: "/reviewer", id: "v2s", kind: "started" },
    { type: "subAgentActivity", agentThreadId: "v2", agentPath: "/reviewer", id: "v2c", kind: "completed" },
  ] }]);
  subagents.codexThread({ id: "unrelated", parentThreadId: "another-root" }, true);
  subagents.codexThread({ id: "nested", parentThreadId: "worker", agentNickname: "Nested" }, true);
  assert.deepEqual(subagents.getSnapshot().map(child => [child.id, child.status]), [
    ["worker", "unknown"], ["v2", "completed"], ["nested", "unknown"],
  ]);
  assert.equal(subagents.getSnapshot()[2].parent, "worker");
  assert.deepEqual(codexTranscript([{items:[{id:"msg",type:"agentMessage",text:"Visible"},{id:"private",type:"reasoning",text:"Private"}]}])
    .map(entry => entry.text), ["Visible"]);
});

test("Claude pairs starts and public deltas with the inner agent, rejects stale run closure", () => {
  const subagents = new NativeSubagents("claude");
  subagents.bind("parent");
  subagents.claude({ type: "system", subtype: "task_started", task_type: "local_bash", task_id: "bash" });
  subagents.claude({ type: "assistant", message: { content: [
    { type: "tool_use", name: "Agent", id: "call", input: { description: "Inspect project" } },
  ] } });
  subagents.claude({ type: "system", subtype: "task_started", task_id: "worker", tool_use_id: "call", task_type: "local_agent", run_id: "01" });
  const stream = event => subagents.claude({type:"stream_event", parent_tool_use_id:"call", event});
  stream({type:"message_start",message:{id:"msg"}});
  stream({type:"content_block_delta",index:0,delta:{type:"text_delta",text:"Reviewing"}});
  subagents.claude({ type: "system", subtype: "task_progress", task_id: "worker", run_id: "01", last_tool_name: "Read" });
  subagents.claude({ type: "assistant", parent_tool_use_id: "call", message: { id: "msg", content: [{ type: "text", text: "Reviewing files" }] } });
  subagents.claude({ type: "system", subtype: "task_notification", status: "completed", task_id: "worker", run_id: "01" });
  subagents.claude({ type: "system", subtype: "task_started", task_id: "worker", tool_use_id: "call", task_type: "local_agent", run_id: "02" });
  subagents.claude({ type: "system", subtype: "task_notification", status: "failed", task_id: "worker", run_id: "01" });
  assert.equal(subagents.getSnapshot().length, 1);
  const [child] = subagents.getSnapshot();
  assert.equal(child.status, "running");
  assert.equal(child.title, "Inspect project");
  assert.deepEqual(child.entries.filter(entry => ["Reviewing files", "Read"].includes(entry.text)).map(entry => entry.text), ["Reviewing files", "Read"]);
  assert.deepEqual(claudeTranscript([{type:"assistant",uuid:"u",message:{content:[{type:"text",text:"Report"}]}}]).map(entry => entry.text), ["Report"]);
});

test("Antigravity distinguishes historical announcements, fresh state and tool-only evidence", () => {
  const subagents = new NativeSubagents("antigravity");
  subagents.bind("parent");
  const announce = (state, historical) => subagents.acp("parent", {sessionUpdate:"subagent_update",sessionId:"child",state}, historical);
  announce({state:"running"}, true);
  assert.equal(subagents.getSnapshot()[0].status, "unknown");
  assert.equal(subagents.isAcpLive("child"), false);
  assert.equal(subagents.acp("outsider", {sessionUpdate:"subagent_update",sessionId:"foreign"}, false), true);
  announce({state:"running"}, false);
  subagents.acp("child", {sessionUpdate:"agent_message_chunk",messageId:"m",content:{type:"text",text:"Working"}}, false);
  subagents.acp("parent", {sessionUpdate:"tool_call",title:"invoke_subagent",toolCallId:"legacy",status:"completed"}, true);
  announce({state:"idle",stopReason:"cancelled"}, false);
  assert.deepEqual(subagents.getSnapshot().map(child => [child.id, child.status]), [["child","interrupted"],["acp-call:legacy","unknown"]]);
  assert.ok(subagents.getSnapshot()[0].entries.some(entry => entry.text === "Working"));
  assert.equal(subagents.isAcpLive("child"), true);
  subagents.disconnected();
  assert.equal(subagents.isAcpLive("child"), false);
});

test("the sidebar renders native descendants beneath their chat and routes team members separately", async () => {
  const source = await readFile(new URL("../src/components/NativeSubagents.tsx", import.meta.url), "utf8");
  const compiled = ts.transpileModule(source, { compilerOptions: {
    target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX,
  } }).outputText;
  const tab = { id: "sidebar-fixture", agentTeam: { workers: [{ id: "member", name: "Lector" }] } };
  const store = natives.nativeSubagents(tab.id);
  store.bind("parent");
  store.codexThread({ id: "first", parentThreadId: "parent", agentNickname: "First" });
  store.codexThread({ id: "nested", parentThreadId: "first", agentNickname: "Nested" });
  store.setTeamSnapshot(new Map([["member", "completed"]]));
  let expanded = true;
  const jsx = (type, props) => ({ type, props });
  const deps = {
    react: { useEffect() {}, useId: () => "branch", useState: () => [expanded, change => { expanded = change(expanded); }],
      useSyncExternalStore: (_, snapshot) => snapshot() },
    "react/jsx-runtime": { jsx, jsxs: jsx, Fragment: "Fragment" },
    "../nativeSubagents": natives, "./chat/ChatItems": {}, "./Icons": { ChevronIcon: "Chevron" }, "./NativeSubagents.css": {},
  };
  const exports = {};
  new Function("require", "exports", compiled)(name => deps[name], exports);
  const selections = [];
  const render = () => exports.SubagentBranch({ tab, select: choice => selections.push(choice), renderChat: (toggle, count) => ({ toggle, count }) });
  const [parent, toggle, list] = render().props.children;
  assert.equal(parent.count, 3);
  assert.equal(parent.toggle, undefined);
  assert.equal(toggle.props["aria-expanded"], true);
  const [nativeLabel, [first], teamLabel, [member]] = list.props.children.type(list.props.children.props).props.children;
  assert.deepEqual([nativeLabel.props.children, teamLabel.props.children], ["Nativos", "Equipo Trex"]);
  const [firstButton, nestedList] = first.props.children;
  assert.equal(firstButton.props.title.split(" · ")[0], "First");
  nestedList.props.children[0].props.children[0].props.onClick();
  member.props.children[0].props.onClick();
  assert.deepEqual(selections, [
    { tab: tab.id, id: "nested", source: "native" },
    { tab: tab.id, id: "member", source: "team" },
  ]);
  toggle.props.onClick();
  assert.equal(render().props.children[2].props.hidden, true);
});

test("the top bar never covers the header of a subagent view", async () => {
  const read = async file => (await readFile(new URL("../src/" + file, import.meta.url), "utf8")).replace(/\/\*[\s\S]*?\*\//g, "");
  const [native, team, styles] = await Promise.all(["components/NativeSubagents.css", "components/AgentTeamView.css", "styles.css"].map(read));
  // Fixed bar: the same space the chat reserves. Immersive: the view moves down while the bar is shown.
  assert.match(native, /\.native-subagent-view \{[^}]*inset: var\(--chat-header-space, 0px\) 0 0;/);
  assert.match(native, /\.bar-slot\.auto-hide\.shown ~ \.terminals \.native-subagent-view \{ inset-block-start: var\(--header-h\);/);
  assert.match(team, /\.agent-subchat \{[^}]*padding-top: var\(--chat-header-space, 0px\);/);
  assert.match(team, /\.bar-slot\.auto-hide\.shown ~ \.terminals \.agent-subchat \{ padding-top: var\(--header-h\);/);
  // Split view: right below the pane header.
  const paneHeader = styles.match(/\.split-pane-header \{[^}]*\bheight: (\d+px)/)[1];
  assert.equal(native.match(/\.split-pane > \.native-subagent-view \{ inset-block-start: (\d+px)/)[1], paneHeader);
});

test("in split view the panes move down with the immersive bar and terminals keep their size", async () => {
  const styles = await readFile(new URL("../src/styles.css", import.meta.url), "utf8");
  const slot = styles.match(/:has\(> \.terminals > \.split-pane\) > \.bar-slot\.auto-hide\.shown \{ height: var\(--header-h\); transition: height ([^;]+);/);
  const terminal = styles.match(/\.bar-slot\.auto-hide\.shown ~ \.terminals \.split-pane \.terminal-view \{ margin-bottom: calc\(var\(--header-h\) \* -1 \* var\(--pane-share, 1\)\); transition: margin-bottom ([^;]+);/);
  // Same curve: the space the pane loses and the overflow of its terminal cancel out in every frame.
  assert.equal(slot[1], terminal[1]);
});
