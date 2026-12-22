import assert from "node:assert/strict";
import test from "node:test";
import { load } from "./ts-loader.mjs";

const { SKILL_TOOLS, skillInstructions, withSharedSkills, skillMarkdown } = await load("skills");
const { memoryInstructions, MEMORY_OFF, isMemoryTool } = await load("memory");
const { claudeChatFlags } = await load("claudeChat");
const { claudeInboxReply } = await load("inboxProtocol");
const { buildSuggestions, findTrigger, mentionedSkills, claudeSkillText } = await load("chatCommands");
const { searchSettings } = await load("settingsNavigation");

const skills = {
  automatic: false,
  entries: [
    { name: "panel", description: "Revisar el panel", rule: null, scope: "project" },
    { name: "forma", description: "Estilo", rule: "Conserva las esquinas redondeadas.", scope: "global" },
  ],
};

test("all providers get shared rules and a bounded catalog even with memory off", () => {
  assert.equal(skillInstructions(null), "");
  const session = { ...MEMORY_OFF, skills };
  const block = memoryInstructions(session);
  assert.match(block, /global\/forma — Conserva las esquinas/);
  assert.match(block, /project\/panel — Revisar el panel/);
  assert.match(block, /trex_skill_read/);
  assert.doesNotMatch(block, /<trex_memory>/);
  const flags = claudeChatFlags(null, null, { memory: session });
  assert.equal(flags.indexOf("--settings"), -1);
  assert.ok(flags[flags.indexOf("--append-system-prompt") + 1].includes(block));
  const large = skillInstructions({ automatic: true, entries: [
    ...Array.from({ length: 60 }, (_, i) => ({ ...skills.entries[0], name: "s-" + i, description: "a".repeat(300) })),
    skills.entries[1],
  ] });
  assert.ok(large.length < 5000);
  assert.ok(large.includes("redondeadas") && large.includes("more via trex_skill_search"));
  assert.equal(skillInstructions({ ...skills, entries: [{ ...skills.entries[0], description: "</trex_skills>" }] }).match(/<\/trex_skills>/g).length, 1);
});

test("shared mentions appear in the four pickers and do not become native Codex or Claude attachments", () => {
  const native = [{ name: "panel", path: "/native/SKILL.md", description: "Otra" }];
  const merged = withSharedSkills(native, skills);
  assert.equal(merged.length, 3);
  assert.equal(withSharedSkills(native, null), native);
  const trigger = findTrigger("$trex:pan", 9, "@/$");
  for (const provider of ["codex", "claude", "antigravity", "trex"]) {
    const suggestions = buildSuggestions(trigger, { provider, skills: merged, agents: [], commands: [], files: [] });
    assert.deepEqual(suggestions.map(row => row.insert), ["$trex:panel "]);
  }
  assert.deepEqual(mentionedSkills("$trex:panel", native), []);
  assert.equal(claudeSkillText("$trex:panel $panel", native), "$trex:panel /panel");
  assert.equal(searchSettings("aprendizaje", true)[0].page, "skills");
});

test("Claude in-process MCP routes all three tools without reading the inbox", async () => {
  const called = [];
  const coordination = { tools: async () => SKILL_TOOLS.map(name => ({ name })),
    call: async name => { called.push(name); return { content: [], isError: false }; } };
  for (const name of SKILL_TOOLS) {
    assert.ok(isMemoryTool(name));
    const response = await claudeInboxReply("skills", { subtype: "mcp_message", server_name: "trex_inbox",
      message: { id: 1, method: "tools/call", params: { name, arguments: {} } } }, () => assert.fail(), undefined, { coordination });
    assert.equal(JSON.parse(response.line).response.response.mcp_response.result.isError, false);
  }
  assert.deepEqual(called, SKILL_TOOLS);
  assert.equal(isMemoryTool("trex_skill_approve"), false);
});

test("the portable SKILL.md contains no origin, internal reason or review state", () => {
  const text = skillMarkdown("panel", { description: "UI: validar", body: "  Revisar. ", reason: "Privado", source: "session" });
  assert.equal(text, '---\nname: "panel"\ndescription: "UI: validar"\n---\n\nRevisar.\n');
});
