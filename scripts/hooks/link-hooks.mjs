// Links Winsle to ai_assistant Code (~/.ai_assistant/settings.json) and Antigravity (~/.gemini/config/hooks.json).
// Run by toggle-winsle.ps1 on every start. Idempotent; backs up (*.bak-winsle-<timestamp>) only before a real change.
import fs from "node:fs";
import path from "node:path";
import os from "node:os";

const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const localBin = path.join(process.env.LOCALAPPDATA ?? "", "Winsle", "bin");
fs.mkdirSync(localBin, { recursive: true });

const hookExe = path.join(localBin, "winsle-hook.exe").replace(/\\/g, "/");
const load = (f) =>
  fs.existsSync(f) ? JSON.parse(fs.readFileSync(f, "utf8").replace(/^﻿/, "")) : {};

let changed = false;
const save = (f, before, obj) => {
  const next = JSON.stringify(obj, null, 2);
  if (next === before) return;
  fs.mkdirSync(path.dirname(f), { recursive: true });
  if (fs.existsSync(f)) fs.copyFileSync(f, `${f}.bak-winsle-${stamp}`);
  fs.writeFileSync(f, next);
  changed = true;
};

// ai_assistant Code: update only if ~/.ai_assistant directory exists
const ccDir = path.join(os.homedir(), ".ai_assistant");
const cc = path.join(ccDir, "settings.json");
if (fs.existsSync(ccDir)) {
  const EVENTS = [
    ["SessionStart", 10], ["SessionEnd", 10], ["UserPromptSubmit", 10], ["PreToolUse", 10],
    ["PostToolUse", 10], ["PostToolUseFailure", 10], ["PermissionRequest", 120], ["Notification", 10],
    ["Stop", 10], ["StopFailure", 10], ["SubagentStart", 10], ["SubagentStop", 10],
  ];
  const s = load(cc);
  const ccBefore = JSON.stringify(s, null, 2);
  s.hooks ??= {};
  for (const [ev, timeout] of EVENTS) {
    const list = (s.hooks[ev] ?? []).filter(
      (e) => !(e.hooks ?? []).some((h) => /winsle-hook/.test(String(h.command ?? ""))),
    );
    list.push({ hooks: [{ type: "command", command: `"${hookExe}" ${ev}`, timeout }] });
    s.hooks[ev] = list;
  }
  save(cc, ccBefore, s);
}

// Antigravity: ~/.gemini/config/hooks.json
// Copy bridge into %LOCALAPPDATA%\Winsle\bin to guarantee a space-free path on Windows.
const srcBridge = path.join(import.meta.dirname, "antigravity-bridge.mjs");
const destBridge = path.join(localBin, "antigravity-bridge.mjs");
fs.copyFileSync(srcBridge, destBridge);

// Batch launcher for cmd.exe compatibility without quote issues
const destCmd = path.join(localBin, "winsle-bridge.cmd");
fs.writeFileSync(destCmd, '@echo off\r\nnode "%~dp0antigravity-bridge.mjs" %*\r\n');

const bridgeCmdPath = destCmd.replace(/\\/g, "/");
const flatCmd = (ev) => [{ type: "command", command: `${bridgeCmdPath} ${ev}`, timeout: 5 }];
const groupedCmd = (ev) => [{ matcher: ".*", hooks: [{ type: "command", command: `${bridgeCmdPath} ${ev}`, timeout: 5 }] }];

const ag = path.join(os.homedir(), ".gemini", "config", "hooks.json");
const h = load(ag);
const agBefore = JSON.stringify(h, null, 2);

h.winsle = {
  enabled: true,
  SessionStart: flatCmd("SessionStart"),
  PreInvocation: flatCmd("PreInvocation"),
  PreToolUse: groupedCmd("PreToolUse"),
  PostToolUse: groupedCmd("PostToolUse"),
  Stop: flatCmd("Stop"),
};
save(ag, agBefore, h);

console.log(`${changed ? "Linked" : "Already linked"}.\n  Antigravity: ${ag}${fs.existsSync(ccDir) ? `\n  ai_assistant Code: ${cc}` : ""}`);
