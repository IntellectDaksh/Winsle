import { invoke } from "@tauri-apps/api/core";

const canvas = document.getElementById("c") as HTMLCanvasElement;
const ctx = canvas.getContext("2d")!;
const bar = document.getElementById("bar") as HTMLDivElement;
const input = document.getElementById("q") as HTMLInputElement;
const askBtn = document.getElementById("ask") as HTMLButtonElement;
const cancelBtn = document.getElementById("cancel") as HTMLButtonElement;

let drawing = false;
let pts: { x: number; y: number }[] = [];
let box: { x: number; y: number; w: number; h: number } | null = null;

function resize() {
  canvas.width = window.innerWidth;
  canvas.height = window.innerHeight;
  draw();
}

function draw() {
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  if (pts.length > 1) {
    ctx.strokeStyle = "#7dd3fc";
    ctx.lineWidth = 2.5;
    ctx.lineJoin = "round";
    ctx.beginPath();
    ctx.moveTo(pts[0].x, pts[0].y);
    for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i].x, pts[i].y);
    ctx.stroke();
  }
  if (box) {
    ctx.clearRect(box.x, box.y, box.w, box.h);
    ctx.strokeStyle = "#fff";
    ctx.lineWidth = 1.5;
    ctx.setLineDash([5, 4]);
    ctx.strokeRect(box.x, box.y, box.w, box.h);
    ctx.setLineDash([]);
  }
}

function computeBox() {
  if (pts.length < 2) return null;
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const p of pts) {
    if (p.x < minX) minX = p.x;
    if (p.y < minY) minY = p.y;
    if (p.x > maxX) maxX = p.x;
    if (p.y > maxY) maxY = p.y;
  }
  const w = Math.round(maxX - minX);
  const h = Math.round(maxY - minY);
  if (w < 12 || h < 12) return null;
  return { x: Math.round(minX), y: Math.round(minY), w, h };
}

canvas.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  bar.style.display = "none";
  drawing = true;
  pts = [{ x: e.clientX, y: e.clientY }];
  box = null;
  draw();
});

canvas.addEventListener("pointermove", (e) => {
  if (!drawing) return;
  pts.push({ x: e.clientX, y: e.clientY });
  box = computeBox();
  draw();
});

canvas.addEventListener("pointerup", () => {
  if (!drawing) return;
  drawing = false;
  box = computeBox();
  draw();
  if (!box) return;
  bar.style.display = "flex";
  bar.style.left = `${Math.min(window.innerWidth - 360, Math.max(12, box.x))}px`;
  bar.style.top = `${Math.min(window.innerHeight - 52, box.y + box.h + 10)}px`;
  input.value = "";
  input.focus();
});

async function submit() {
  if (!box) return;
  const dpr = window.devicePixelRatio || 1;
  const sx = Math.round((window.screenX + box.x) * dpr);
  const sy = Math.round((window.screenY + box.y) * dpr);
  const sw = Math.round(box.w * dpr);
  const sh = Math.round(box.h * dpr);
  const prompt = input.value.trim();
  box = null;
  pts = [];
  bar.style.display = "none";
  draw();
  await invoke("snip_ask", { x: sx, y: sy, w: sw, h: sh, prompt }).catch(() => {});
}

function cancel() {
  box = null;
  pts = [];
  bar.style.display = "none";
  void invoke("snip_close_overlay");
}

askBtn.addEventListener("click", () => void submit());
cancelBtn.addEventListener("click", cancel);
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") cancel();
  if (e.key === "Enter" && box) void submit();
});
window.addEventListener("resize", resize);
resize();
