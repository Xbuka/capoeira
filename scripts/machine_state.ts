#!/usr/bin/env bun
/**
 * Pre/post hardware state gate for the self-hosted Mac GPU runner (`capoeira-gpu`).
 *
 *   bun scripts/machine_state.ts pre|post [--max-swap-pct 90]
 *
 * Pure parsing and verdict functions are exported for offline unit tests.
 */
import { appendFileSync } from "node:fs";

export const DEFAULT_GPU_LOCK = "/tmp/capoeira-gpu.lock";
export const MONITORED_PORTS: readonly number[] = [8000, 8011, 8081];
export const DEFAULT_MAX_SWAP_PCT = 90;

export interface MachineSnapshot {
  power: string;
  pressure: string;
  freePct: string;
  swapPct: number;
  swapText: string;
  servePids: string[];
  listeners: string[];
  lockHolders: string[];
}

export function parsePower(pmsetOutput: string): string {
  const firstLine = pmsetOutput.split(/\r?\n/, 1)[0] ?? "";
  const match = firstLine.match(/'([^']*)'/);
  return match ? match[1] : firstLine.trim();
}

export function parsePressureLevel(sysctlOutput: string): string {
  switch (sysctlOutput.trim()) {
    case "1":
      return "normal";
    case "2":
      return "warn";
    case "4":
      return "critical";
    default:
      return "unknown";
  }
}

export function parseFreePct(memPressureOutput: string): string {
  for (const line of memPressureOutput.split(/\r?\n/)) {
    const idx = line.indexOf(": ");
    if (idx !== -1 && line.toLowerCase().includes("free percentage")) {
      return line.slice(idx + 2).trim();
    }
  }
  return "";
}

export function parseSwapUsage(swapOutput: string): { swapPct: number; swapText: string } {
  const totalMatch = swapOutput.match(/total\s*=\s*([0-9.]+M)/i);
  const usedMatch = swapOutput.match(/used\s*=\s*([0-9.]+M)/i);
  const totalToken = totalMatch?.[1] ?? "0M";
  const usedToken = usedMatch?.[1] ?? "0M";
  const total = Number(totalToken.replace(/M$/i, ""));
  const used = Number(usedToken.replace(/M$/i, ""));
  const swapPct =
    Number.isFinite(total) && total > 0 && Number.isFinite(used)
      ? Math.trunc((used * 100) / total)
      : 0;
  return { swapPct, swapText: `${usedToken} / ${totalToken}` };
}

/** Return an empty string when the host is ready for a GPU run, or a busy reason. */
export function busyReason(snap: MachineSnapshot, maxSwapPct = DEFAULT_MAX_SWAP_PCT): string {
  if (snap.power !== "AC Power") return "not on AC power";
  if (snap.servePids.length > 0) return `serve already running (pid ${snap.servePids.join(" ")})`;
  if (snap.listeners.length > 0) return `listener active on port(s) ${snap.listeners.join(" ")}`;
  if (snap.lockHolders.length > 0) return `GPU lock held by pid ${snap.lockHolders.join(" ")}`;
  if (snap.pressure === "critical") return "memory pressure critical";
  if (snap.swapPct >= maxSwapPct) return `swap ${snap.swapPct}% >= ${maxSwapPct}%`;
  return "";
}

export function leftoverReason(snap: MachineSnapshot): string {
  if (snap.servePids.length > 0) return `leftover serve process (pid ${snap.servePids.join(" ")})`;
  if (snap.lockHolders.length > 0) return `leftover GPU lock holder (pid ${snap.lockHolders.join(" ")})`;
  return "";
}

export function formatMarkdownTable(title: string, verdict: string, snap: MachineSnapshot): string {
  return [
    `### Machine state: ${title}`,
    "",
    "| check | value |",
    "| --- | --- |",
    `| power | ${snap.power} |`,
    `| memory pressure | ${snap.pressure} (free ${snap.freePct || "?"}) |`,
    `| swap used | ${snap.swapText} (${snap.swapPct}%) |`,
    `| serve processes | ${snap.servePids.length > 0 ? snap.servePids.join(" ") : "none"} |`,
    `| listening LLM ports | ${snap.listeners.length > 0 ? snap.listeners.join(" ") : "none"} |`,
    `| GPU lock holders | ${snap.lockHolders.length > 0 ? snap.lockHolders.join(" ") : "none"} |`,
    `| verdict | ${verdict} |`,
    "",
  ].join("\n");
}

export function formatStateJson(when: string, verdict: string, snap: MachineSnapshot): string {
  return JSON.stringify({
    when,
    verdict,
    power: snap.power,
    pressure: snap.pressure,
    free_pct: snap.freePct || null,
    swap_pct: snap.swapPct,
    gpu_lock: snap.lockHolders.length > 0 ? "held" : "free",
    serve_count: snap.servePids.length,
    listener_count: snap.listeners.length,
  });
}

function execText(cmd: string[]): string {
  try {
    const proc = Bun.spawnSync(cmd, { stdout: "pipe", stderr: "ignore" });
    return proc.stdout.toString().trim();
  } catch {
    return "";
  }
}

function splitPids(raw: string): string[] {
  return raw
    .split(/\s+/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function captureSnapshot(): MachineSnapshot {
  const power = parsePower(execText(["pmset", "-g", "batt"]));
  const pressure = parsePressureLevel(execText(["sysctl", "-n", "kern.memorystatus_vm_pressure_level"]));
  const freePct = parseFreePct(execText(["memory_pressure"]));
  const { swapPct, swapText } = parseSwapUsage(execText(["sysctl", "-n", "vm.swapusage"]));
  const servePids = splitPids(execText(["pgrep", "-x", "serve"]));
  const listeners: string[] = [];
  for (const port of MONITORED_PORTS) {
    const pid = execText(["lsof", "-t", `-iTCP:${port}`, "-sTCP:LISTEN"]);
    if (pid) listeners.push(`${port}:${pid.replace(/\s+/g, ",")}`);
  }
  const lockHolders = splitPids(execText(["lsof", "-t", DEFAULT_GPU_LOCK]));
  return { power, pressure, freePct, swapPct, swapText, servePids, listeners, lockHolders };
}

function main(argv: string[]): number {
  const mode = argv[0];
  if (mode !== "pre" && mode !== "post") {
    console.error("usage: machine_state.ts pre|post [--max-swap-pct <n>]");
    return 2;
  }
  const idx = argv.indexOf("--max-swap-pct");
  const maxSwapPct = idx >= 0 && argv[idx + 1] ? Number(argv[idx + 1]) : DEFAULT_MAX_SWAP_PCT;
  const snap = captureSnapshot();
  const reason = mode === "pre" ? busyReason(snap, maxSwapPct) : leftoverReason(snap);
  const verdict = reason ? (mode === "pre" ? `BUSY: ${reason}` : `LEFTOVER: ${reason}`) : mode === "pre" ? "free" : "clean";
  const table = formatMarkdownTable(mode, verdict, snap);
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${table}\n`, "utf8");
  }
  console.log(formatStateJson(mode, verdict, snap));
  return reason ? 1 : 0;
}

if (import.meta.main) {
  process.exit(main(process.argv.slice(2)));
}
