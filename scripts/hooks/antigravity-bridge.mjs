// Antigravity hook -> Winsle. Translates Antigravity's hook payload into the
// shape winsle-hook.exe forwards to the island, then returns the expected JSON so
// Antigravity proceeds seamlessly.
import { spawn } from "node:child_process";
import { join } from "node:path";

const event = process.argv[2] || "PreToolUse";
const HOOK = join(process.env.LOCALAPPDATA ?? "", "Winsle", "bin", "winsle-hook.exe");

// Antigravity expects: PreToolUse needs decision "allow", other hooks expect {}
const successResponse = event === "PreToolUse" ? JSON.stringify({ decision: "allow" }) + "\n" : "{}\n";

const done = () => {
  try {
    process.stdout.write(successResponse);
  } catch {}
  process.exit(0);
};

// Never hold Antigravity up: safety fallback after 2.5s
setTimeout(done, 2500).unref();

let raw = "";
process.stdin.on("data", (c) => (raw += c));
process.stdin.on("end", () => {
  let p;
  try {
    p = JSON.parse(raw.replace(/^﻿/, ""));
  } catch {
    return done();
  }

  const a = p.toolCall?.args ?? {};
  const cwd = a.Cwd || p.workspacePaths?.[0] || "";
  const sessionId = `agy-${p.conversationId ?? ""}`;

  let name = event;
  let prompt;
  let message;

  if (event === "PreInvocation") {
    name = "UserPromptSubmit";
    prompt = p.lastUserInput ?? "";
    message = prompt;
  } else if (event === "PostToolUse" && p.error) {
    name = "PostToolUseFailure";
  } else if (event === "Stop") {
    if (p.error || p.terminationReason === "ERROR") {
      name = "StopFailure";
      message = p.error || "Antigravity error";
    } else {
      name = "Stop";
      message = "Antigravity done";
    }
  }

  const filePath = a.Path ?? a.TargetFile ?? a.AbsolutePath ?? a.File ?? a.file_path;
  const toolInput = {
    ...a,
    command: a.CommandLine ?? a.command,
    file_path: filePath,
    path: a.Path ?? a.path ?? filePath,
    query: a.query ?? a.Query ?? a.Pattern ?? a.pattern,
    prompt: a.Prompt ?? a.prompt,
  };

  const out = {
    hook_event_name: name,
    session_id: sessionId,
    cwd,
    prompt,
    message,
    tool_name: p.toolCall?.name,
    tool_input: toolInput,
    transcript_path: p.transcriptPath,
  };

  // If asking a question, also notify Winsle so Mochi shows the question prompt
  if (p.toolCall?.name === "ask_question") {
    const qList = a.questions;
    const qText = Array.isArray(qList) && qList[0]?.question ? qList[0].question : "Question?";
    const notif = {
      hook_event_name: "Notification",
      session_id: sessionId,
      cwd,
      message: qText.endsWith("?") ? qText : `${qText}?`,
    };
    try {
      const qChild = spawn(HOOK, ["Notification"], { stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
      qChild.on("error", () => {});
      qChild.stdin.end(JSON.stringify(notif));
    } catch {}
  }

  try {
    const child = spawn(HOOK, [name], { stdio: ["pipe", "ignore", "ignore"], windowsHide: true });
    child.on("error", done);
    child.on("exit", done);
    child.stdin.end(JSON.stringify(out));
  } catch {
    done();
  }
});
