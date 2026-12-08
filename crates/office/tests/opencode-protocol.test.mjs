import assert from "node:assert/strict"
import test from "node:test"
import { officePayload, sessionSnapshot, usageLimitSnapshot } from "../src/integrations/opencode-protocol.mjs"

test("OpenCode session snapshots make current root and child sessions visible without private fields", () => {
  const payloads = sessionSnapshot([
    { id: "root-1", title: "PRIVATE_TITLE", directory: "/private/project", agent: "team-lead", model: { providerID: "local", id: "coder" }, time: { updated: 98_000 } },
    { id: "child-1", parentID: "root-1", title: "PRIVATE_CHILD", directory: "/private/project", agent: "architect", time: { updated: -500_000 } },
  ], 100_000)

  assert.deepEqual(payloads, [
    { event: "session.created", session_id: "root-1", agent: "team-lead", model: "local/coder" },
    { event: "session.execution.started", session_id: "root-1", agent: "team-lead", model: "local/coder", phase: "planning" },
    { event: "session.created", session_id: "child-1", parent_session_id: "root-1", agent: "architect" },
  ])
  assert.doesNotMatch(JSON.stringify(payloads), /PRIVATE_|directory|\/private\/project/)
})

test("OpenCode tool events export the tool name but omit tool input and content", () => {
  const event = {
    type: "session.tool.input.started",
    data: {
      sessionID: "sess-1",
      id: "call-1",
      name: "write",
      input: { content: "PRIVATE_SOURCE" },
      text: "PRIVATE_PROMPT",
    },
  }
  const payload = officePayload(event, { directory: "/work/project", agent: "local-coder", model: "ollama/granite4:micro-h" })
  assert.deepEqual(payload, {
    event: "session.tool.input.started",
    session_id: "sess-1",
    agent: "local-coder",
    model: "ollama/granite4:micro-h",
    tool_name: "write",
  })
  assert.doesNotMatch(JSON.stringify(payload), /PRIVATE_(SOURCE|PROMPT)|\/work\/project|cwd/)
})

test("OpenCode usage event exports only cumulative token and cost fields", () => {
  const event = {
    type: "session.usage.updated",
    data: {
      sessionID: "sess-2",
      cost: 0.012,
      tokens: { input: 100, output: 20, reasoning: 7, cache: { read: 5, write: 3 } },
      title: "PRIVATE_TITLE",
    },
  }
  const payload = officePayload(event, { directory: "/work/project", parentID: "parent-1", agent: "foreman", model: "amazon-bedrock/nemotron-32k" })
  assert.deepEqual(payload, {
    event: "session.usage.updated",
    session_id: "sess-2",
    parent_session_id: "parent-1",
    agent: "foreman",
    model: "amazon-bedrock/nemotron-32k",
    cost: 0.012,
    tokens: { input: 100, output: 20, cache: { read: 5, write: 3 } },
  })
  assert.doesNotMatch(JSON.stringify(payload), /PRIVATE_TITLE/)
})

test("OpenCode permission and idle events export metadata only", () => {
  const asked = officePayload({
    type: "permission.asked",
    data: { sessionID: "sess-3", id: "permission-1", permission: "shell", patterns: ["rm -rf *"], metadata: { command: "PRIVATE_COMMAND" }, reason: "PRIVATE_REASON" },
  }, { agent: "qa-reviewer", model: "opencode-go/qwen3.8-flash" })
  assert.deepEqual(asked, {
    event: "permission.asked",
    session_id: "sess-3",
    agent: "qa-reviewer",
    model: "opencode-go/qwen3.8-flash",
  })
  assert.doesNotMatch(JSON.stringify(asked), /PRIVATE_|rm -rf|permission-1/)

  const replied = officePayload({ type: "permission.replied", data: { sessionID: "sess-3", reply: "always", reason: "PRIVATE_REASON" } })
  assert.deepEqual(replied, { event: "permission.replied", session_id: "sess-3" })
  assert.doesNotMatch(JSON.stringify(replied), /PRIVATE_|always/)

  const idle = officePayload({ type: "session.idle", data: { sessionID: "sess-3", title: "PRIVATE_TITLE", status: { type: "idle" } } })
  assert.deepEqual(idle, { event: "session.idle", session_id: "sess-3" })
  assert.doesNotMatch(JSON.stringify(idle), /PRIVATE_|status/)
})

test("OpenCode status events expose only the lifecycle status", () => {
  const payload = officePayload({
    type: "session.status",
    properties: { sessionID: "sess-4", status: { type: "retry", message: "PRIVATE_ERROR", attempt: 2 } },
  })
  assert.deepEqual(payload, { event: "session.status", session_id: "sess-4", status: "retry" })
  assert.doesNotMatch(JSON.stringify(payload), /PRIVATE_ERROR|attempt/)
})

test("OpenCode execution start is shown as the planning phase", () => {
  const payload = officePayload({ type: "session.execution.started", data: { sessionID: "sess-plan" } })
  assert.deepEqual(payload, { event: "session.execution.started", session_id: "sess-plan", phase: "planning" })
})

test("OpenCode usage limits keep only bounded meters and omit workspace identity", () => {
  const payload = usageLimitSnapshot({
    location: { directory: "/private/project" },
    data: {
      workspace: { id: "PRIVATE_WORKSPACE_ID", name: "PRIVATE_WORKSPACE", usageURL: "PRIVATE_URL" },
      go: {
        rolling: { percent: 100, limited: true, resetsAt: 1_800_000_000_000 },
        weekly: { percent: 40, limited: false, resetsAt: 1_800_100_000_000 },
        monthly: { percent: 20, limited: false, resetsAt: 1_800_200_000_000 },
      },
      budgets: [{ id: "PRIVATE_BUDGET", limit: 100, spent: 20, models: [{ name: "PRIVATE_MODEL" }] }],
    },
  })
  assert.deepEqual(payload, {
    event: "opencode.usage.limits",
    status: "available",
    rolling: { percent: 100, limited: true, resets_at_ms: 1_800_000_000_000 },
    weekly: { percent: 40, limited: false, resets_at_ms: 1_800_100_000_000 },
    monthly: { percent: 20, limited: false, resets_at_ms: 1_800_200_000_000 },
  })
  assert.doesNotMatch(JSON.stringify(payload), /PRIVATE_|\/private\/project|usageURL/)
})
