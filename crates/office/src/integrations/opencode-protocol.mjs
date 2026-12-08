// AGENT_OFFICE_MANAGED_PROTOCOL v1
const EVENTS = new Set([
  "session.created", "session.agent.selected", "session.model.selected",
  "session.execution.started", "session.execution.succeeded", "session.execution.failed",
  "session.execution.interrupted", "session.step.started", "session.step.failed",
  "session.tool.input.started", "session.tool.success", "session.tool.failed",
  "session.usage.updated", "session.status", "session.idle", "session.deleted",
  "permission.asked", "permission.replied",
])

const finite = (n) => typeof n === "number" && Number.isFinite(n) && n >= 0 ? n : undefined
const text = (s) => typeof s === "string" && s.length > 0 ? s.slice(0, 512) : undefined

export function officePayload(event, meta = {}) {
  if (!event || !EVENTS.has(event.type)) return null
  const rawData = event.data ?? event.properties
  const data = rawData && typeof rawData === "object" ? rawData : {}
  const out = { event: event.type }
  const session = text(data.sessionID)
  const parent = text(meta.parentID ?? data.parentID)
  const agent = text(meta.agent)
  const model = text(meta.model)
  if (session) out.session_id = session
  if (parent) out.parent_session_id = parent
  if (agent) out.agent = agent
  if (model) out.model = model
  if (event.type.startsWith("session.tool.")) {
    const name = text(data.name ?? meta.toolByCall?.get(data.id))
    if (name) out.tool_name = name
  }
  if (event.type === "session.usage.updated") {
    const tokens = data.tokens ?? {}
    const kept = {}
    for (const key of ["input", "output"]) {
      const value = finite(tokens[key]); if (value !== undefined) kept[key] = value
    }
    const cache = {}
    for (const key of ["read", "write"]) {
      const value = finite(tokens.cache?.[key]); if (value !== undefined) cache[key] = value
    }
    if (Object.keys(cache).length) kept.cache = cache
    if (Object.keys(kept).length) out.tokens = kept
    const cost = finite(data.cost); if (cost !== undefined) out.cost = cost
  }
  if (event.type === "session.execution.started") out.phase = "planning"
  if (event.type === "session.status" && ["idle", "busy", "retry"].includes(data.status?.type)) out.status = data.status.type
  return out
}

// A bounded, metadata-only snapshot closes the gap left by OpenCode's non-replaying event stream.
// Recent sessions are shown as planning; older ones are registered as idle until live events arrive.
export function sessionSnapshot(sessions, now = Date.now(), activeWindowMs = 120_000) {
  if (!Array.isArray(sessions)) return []
  const out = []
  for (const session of sessions.slice(0, 30)) {
    const id = text(session?.id)
    if (!id) continue
    const meta = Object.fromEntries(Object.entries({
      session_id: id,
      parent_session_id: text(session.parentID),
      agent: text(session.agent),
      model: typeof session.model === "string"
        ? text(session.model)
        : session.model && typeof session.model.providerID === "string" && typeof session.model.id === "string"
          ? text(`${session.model.providerID}/${session.model.id}`)
          : undefined,
    }).filter(([, value]) => value !== undefined))
    out.push({ event: "session.created", ...meta })
    const updated = session?.time?.updated
    if (typeof updated === "number" && updated <= now + 30_000 && now - updated <= activeWindowMs) {
      out.push({ event: "session.execution.started", ...meta, phase: "planning" })
    }
  }
  return out
}

// Keep only public quota fields; workspace names, IDs, model names, and API URLs stay local.
export function usageLimitSnapshot(response) {
  const data = response?.data && typeof response.data === "object" ? response.data : response
  const go = data?.go && typeof data.go === "object" ? data.go : undefined
  const out = { event: "opencode.usage.limits", status: go ? "available" : "unavailable" }
  if (!go) return out
  for (const key of ["rolling", "weekly", "monthly"]) {
    const meter = go[key]
    if (!meter || typeof meter !== "object") continue
    const percent = finite(meter.percent)
    const resetsAt = finite(meter.resetsAt)
    if (percent === undefined || resetsAt === undefined || typeof meter.limited !== "boolean") continue
    out[key] = { percent: Math.min(100, percent), limited: meter.limited, resets_at_ms: resetsAt }
  }
  return out
}
