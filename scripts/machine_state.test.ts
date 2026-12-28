import { describe, expect, test } from "bun:test";
import {
  busyReason,
  formatMarkdownTable,
  formatStateJson,
  leftoverReason,
  parseFreePct,
  parsePower,
  parsePressureLevel,
  parseSwapUsage,
  type MachineSnapshot,
} from "./machine_state";

const CLEAN_SNAPSHOT: MachineSnapshot = {
  power: "AC Power",
  pressure: "normal",
  freePct: "68%",
  swapPct: 12,
  swapText: "128.00M / 1024.00M",
  servePids: [],
  listeners: [],
  lockHolders: [],
};

describe("machine_state parsers", () => {
  test("parses power, pressure level, free pct, and swap usage", () => {
    expect(parsePower("Now drawing from 'AC Power'\n -InternalBattery-0")).toBe("AC Power");
    expect(parsePower("Now drawing from 'Battery Power'")).toBe("Battery Power");
    expect(parsePressureLevel("1\n")).toBe("normal");
    expect(parsePressureLevel("2")).toBe("warn");
    expect(parsePressureLevel("4")).toBe("critical");
    expect(parsePressureLevel("9")).toBe("unknown");
    expect(parseFreePct("System-wide memory free percentage: 71%\n")).toBe("71%");
    expect(parseSwapUsage("total = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)")).toEqual({
      swapPct: 25,
      swapText: "512.00M / 2048.00M",
    });
  });
});

describe("machine_state pre/post verdicts", () => {
  test("accepts clean host on AC power", () => {
    expect(busyReason(CLEAN_SNAPSHOT, 90)).toBe("");
    expect(leftoverReason(CLEAN_SNAPSHOT)).toBe("");
  });

  test("blocks on battery, active serve, port listener, lock holder, critical pressure, or high swap", () => {
    expect(busyReason({ ...CLEAN_SNAPSHOT, power: "Battery Power" })).toContain("AC power");
    expect(busyReason({ ...CLEAN_SNAPSHOT, servePids: ["4242"] })).toContain("4242");
    expect(busyReason({ ...CLEAN_SNAPSHOT, listeners: ["8011:99"] })).toContain("8011");
    expect(busyReason({ ...CLEAN_SNAPSHOT, lockHolders: ["77"] })).toContain("77");
    expect(busyReason({ ...CLEAN_SNAPSHOT, pressure: "critical" })).toContain("critical");
    expect(busyReason({ ...CLEAN_SNAPSHOT, swapPct: 92 }, 90)).toContain("92%");
  });

  test("flags leftover serve or GPU lock on post-flight", () => {
    expect(leftoverReason({ ...CLEAN_SNAPSHOT, servePids: ["123"] })).toContain("serve");
    expect(leftoverReason({ ...CLEAN_SNAPSHOT, lockHolders: ["456"] })).toContain("GPU lock");
  });

  test("formats deterministic markdown summary and JSON snapshot", () => {
    const md = formatMarkdownTable("pre", "free", CLEAN_SNAPSHOT);
    expect(md).toContain("### Machine state: pre");
    expect(md).toContain("| verdict | free |");
    const parsed = JSON.parse(formatStateJson("pre", "free", CLEAN_SNAPSHOT));
    expect(parsed).toEqual({
      when: "pre",
      verdict: "free",
      power: "AC Power",
      pressure: "normal",
      free_pct: "68%",
      swap_pct: 12,
      gpu_lock: "free",
      serve_count: 0,
      listener_count: 0,
    });
  });
});
