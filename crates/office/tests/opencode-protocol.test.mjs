import assert from "node:assert/strict"
import test from "node:test"
import { freshSnapshot, officePayload, sessionSnapshot, usageLimitSnapshot } from "../src/integrations/opencode-protocol.mjs"

test("OpenCode session snapshots make current root and child sessions visible without private fields", () => {
  const payloads = sessionSnapshot([
    { id: "root-1", title: "PRIVATE_TITLE", directory: "/private/project", agent: "team-lead", model: { providerID: "local", id: "coder" }, time: { updated: 98_000 } },
    { id: "child-1", parentID: "root-1", title: "PRIVATE_CHILD", directory: "/private/project", agent: "architect", time: { updated: -500_000 } },
  ], 100_000)

  assert.deepEqual(payloads, [
    { event: "session.created", session_id: "root-1", cwd: "/private/project", agent: "team-lead", model: "local/coder" },
    { event: "session.execution.started", session_id: "root-1", cwd: "/private/project", agent: "team-lead", model: "local/coder", phase: "planning" },
    { event: "session.created", session_id: "child-1", cwd: "/private/project", parent_session_id: "root-1", agent: "architect" },
  ])
  assert.doesNotMatch(JSON.stringify(payloads), /PRIVATE_|"directory"/)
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

  const withCwd = officePayload(event, { cwd: "/work/project", agent: "local-coder" })
  assert.equal(withCwd.cwd, "/work/project")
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

test("sessionSnapshot falls back to cwd argument and prefers session.directory", () => {
  const payloads = sessionSnapshot([
    { id: "a", directory: "/own/dir", time: { updated: 100_000 } },
    { id: "b", time: { updated: 100_000 } },
  ], 100_000, 120_000, { cwd: "/fallback" })
  const created = payloads.filter((p) => p.event === "session.created")
  assert.equal(created[0].cwd, "/own/dir")
  assert.equal(created[1].cwd, "/fallback")
})

test("sessionSnapshot drops sessions outside the recency window and caps at 30", () => {
  const now = 10_000_000
  const stale = { id: "old", time: { updated: now - 31 * 60_000 } }
  const fresh = { id: "new", time: { updated: now - 10 * 60_000 } }
  const noTime = { id: "none" }
  const out = sessionSnapshot([stale, fresh, noTime], now)
  assert.deepEqual(out.map((p) => p.session_id), ["new"])
  assert.deepEqual(sessionSnapshot([stale], now, 120_000, { recentWindowMs: 60 * 60_000 }).map((p) => p.session_id), ["old"])
  const many = Array.from({ length: 40 }, (_, i) => ({ id: `s${i}`, time: { updated: now } }))
  assert.equal(sessionSnapshot(many, now).filter((p) => p.event === "session.created").length, 30)
})

test("freshSnapshot announces each session once and respects removals", () => {
  const now = 1_000_000
  const sessions = [{ id: "x", time: { updated: now } }, { id: "y", time: { updated: now - 5 * 60_000 } }]
  const announced = new Set(["x"])
  const first = freshSnapshot(sessions, announced, { now, cwd: "/w" })
  assert.deepEqual(first, [{ event: "session.created", session_id: "y", cwd: "/w" }])
  assert.ok(announced.has("y"))
  assert.deepEqual(freshSnapshot(sessions, announced, { now }), [])
  announced.delete("x")
  const again = freshSnapshot(sessions, announced, { now })
  assert.deepEqual(again.map((p) => p.event), ["session.created", "session.execution.started"])
})
