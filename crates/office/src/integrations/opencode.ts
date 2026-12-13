// AGENT_OFFICE_MANAGED_PLUGIN v1
import { Plugin } from "@opencode/plugin"
import { spawn } from "node:child_process"
import { homedir } from "node:os"
import { join } from "node:path"
import { freshSnapshot, officePayload, usageLimitSnapshot } from "./agent-office-protocol.mjs"

const OFFICE_HOOK = __OFFICE_HOOK_JSON__
const TYPES = [
  "session.created", "session.agent.selected", "session.model.selected",
  "session.execution.started", "session.execution.succeeded", "session.execution.failed",
  "session.execution.interrupted", "session.step.started", "session.step.failed",
  "session.tool.input.started", "session.tool.success", "session.tool.failed",
  "session.usage.updated", "session.status", "session.idle", "session.deleted",
  "permission.asked", "permission.replied",
]

const modelName = (value) => {
  if (typeof value === "string") return value
  if (value && typeof value.providerID === "string" && typeof value.id === "string") return `${value.providerID}/${value.id}`
  return undefined
}

function runJsonCommand(command, args) {
  return new Promise((resolve, reject) => {
    let child
    try { child = spawn(command, args, { stdio: ["ignore", "pipe", "ignore"], shell: false, windowsHide: true }) }
    catch (error) { reject(error); return }
    let stdout = ""
    const timer = setTimeout(() => { child.kill(); reject(new Error("OpenCode usage request timed out")) }, 8_000)
    child.stdout.on("data", (chunk) => {
      stdout += chunk.toString()
      if (stdout.length > 64 * 1024) child.kill()
    })
    child.once("error", (error) => { clearTimeout(timer); reject(error) })
    child.once("close", (code) => {
      clearTimeout(timer)
      if (code !== 0 || stdout.length > 64 * 1024) { reject(new Error("OpenCode usage request failed")); return }
      try { resolve(JSON.parse(stdout)) } catch { reject(new Error("OpenCode usage response was not JSON")) }
    })
  })
}

let workingUsageCommand

async function readUsageLimits() {
  const candidates = [
    process.env.OPENCODE_CLI_PATH,
    "/Applications/OpenCode.app/Contents/Resources/opencode-cli",
    join(homedir(), "Applications/OpenCode.app/Contents/Resources/opencode-cli"),
    "opencode-cli",
    "opencode",
  ].filter(Boolean)
  const ordered = [...new Set(workingUsageCommand ? [workingUsageCommand, ...candidates] : candidates)]
  for (const command of ordered) {
    try {
      const result = await runJsonCommand(command, ["api", "GET", "/api/experimental/usage/limits"])
      workingUsageCommand = command
      return result
    }
    catch { if (command === workingUsageCommand) workingUsageCommand = undefined /* Try the next installed OpenCode CLI location. */ }
  }
  return undefined
}

export const AgentOffice = Plugin.define({
  id: "agent-office",
  async setup(ctx) {
    const metadata = new Map()
    const toolByCall = new Map()
    const children = new Set()
    const announced = new Set()
    const abort = new AbortController()
    let closed = false
    let snapshotBusy = false

    function send(payload) {
      if (closed || !payload) return
      if (children.size >= 16) return // best-effort telemetry: drop under bursts
      let child
      try {
        child = spawn(OFFICE_HOOK, ["--source", "opencode", "--hook-event", payload.event], {
          stdio: ["pipe", "ignore", "ignore"], shell: false, windowsHide: true,
        })
      } catch { return }
      children.add(child)
      const timer = setTimeout(() => child.kill(), 500)
      child.once("close", () => { clearTimeout(timer); children.delete(child) })
      child.once("error", () => { clearTimeout(timer); children.delete(child) })
      child.stdin.once("error", () => child.kill())
      try { child.stdin.end(JSON.stringify({ source: "opencode", payload }) + "\n") }
      catch { child.kill() }
    }

    async function onEvent(event) {
      const data = event?.data ?? event?.properties
      const id = data?.sessionID
      if (typeof id !== "string") return
      let meta = metadata.get(id)
      if (!meta && event.type === "session.created") {
        try {
          const session = await ctx.session.get({ sessionID: id })
          meta = { parentID: session.parentID, agent: session.agent, model: modelName(session.model), cwd: session.directory }
        } catch { meta = {} }
      }
      meta ??= {}
      if (event.type === "session.created") announced.add(id)
      if (event.type === "session.deleted") announced.delete(id)
      if (event.type === "session.created") {
        meta = { ...meta, parentID: data.parentID ?? meta.parentID, agent: data.agent ?? meta.agent, model: modelName(data.model) ?? meta.model }
      }
      if (event.type === "session.step.started") {
        meta = { ...meta, agent: data.agent ?? meta.agent, model: modelName(data.model) ?? meta.model }
      }
      if (event.type === "session.agent.selected") meta = { ...meta, agent: data.agent ?? meta.agent }
      if (event.type === "session.model.selected") meta = { ...meta, model: modelName(data.model) ?? meta.model }
      meta.cwd ??= ctx.location.directory
      metadata.set(id, meta)

      if (event.type === "session.tool.input.started" && typeof data.id === "string" && typeof data.name === "string") toolByCall.set(data.id, data.name)
      const enriched = { ...event, data: { ...data } }
      const payload = officePayload(enriched, { ...meta, toolByCall })
      send(payload)
      if (event.type === "session.tool.success" || event.type === "session.tool.failed") toolByCall.delete(data.id)
      if (event.type === "session.deleted") metadata.delete(id)
    }

    async function reconcileSessions() {
      if (closed || snapshotBusy) return
      snapshotBusy = true
      try {
        const page = await ctx.session.list({ directory: ctx.location.directory, limit: 30 })
        const sessions = Array.isArray(page) ? page : page.items ?? page.sessions ?? page.data ?? []
        for (const payload of freshSnapshot(sessions, announced, { cwd: ctx.location.directory })) {
          if (payload.event === "session.created" && payload.cwd && !metadata.has(payload.session_id)) metadata.set(payload.session_id, { cwd: payload.cwd })
          send(payload)
        }
      } catch {
        // Snapshot reconciliation is best-effort; the live event stream remains independent.
      } finally {
        snapshotBusy = false
      }
    }

    async function reconcileUsageLimits() {
      if (closed) return
      try {
        const response = await readUsageLimits()
        if (response) send(usageLimitSnapshot(response))
      } catch { /* Usage display is optional; never affect OpenCode sessions. */ }
    }

    const consume = async () => {
      try {
      for await (const event of ctx.event.subscribe({ types: TYPES, signal: abort.signal })) {
        if (abort.signal.aborted) break
        await onEvent(event)
      }
      } catch { /* OpenCode must work when Agent Office is not running. */ }
      finally {
      closed = true
      for (const child of children) child.kill()
      children.clear()
      metadata.clear()
      toolByCall.clear()
      announced.clear()
      }
    }
    void consume()
    void reconcileSessions()
    const reconcileTimer = setInterval(() => void reconcileSessions(), 10_000)
    void reconcileUsageLimits()
    const usageTimer = setInterval(() => void reconcileUsageLimits(), 5 * 60_000)
    return () => {
      closed = true
      clearInterval(reconcileTimer)
      clearInterval(usageTimer)
      abort.abort()
      for (const child of children) child.kill()
      children.clear()
      metadata.clear()
      toolByCall.clear()
    }
  },
})

export default AgentOffice
