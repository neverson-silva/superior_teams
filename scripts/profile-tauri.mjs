import { appendFileSync, mkdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";

const args = new Map(process.argv.slice(2).map((arg) => {
  const [key, ...value] = arg.replace(/^--/, "").split("=");
  return [key, value.join("=") || "true"];
}));
const durationSeconds = Math.max(5, Number(args.get("seconds") ?? 60));
const intervalMs = Math.max(250, Number(args.get("interval-ms") ?? 1000));
const explicitRootPid = args.has("pid") ? Number(args.get("pid")) : null;
const explicitWebViewPids = (args.get("webview-pids") ?? "").split(",").filter(Boolean).map(Number);
const label = args.get("label") ?? "scenario";
const output = resolve(args.get("output") ?? `artifacts/performance/${new Date().toISOString().replaceAll(":", "-")}-${label}.jsonl`);
mkdirSync(dirname(output), { recursive: true });

function listProcesses() {
  if (process.platform === "win32") {
    const script = "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,WorkingSetSize,Name,CommandLine | ConvertTo-Json -Compress";
    const raw = execFileSync("powershell.exe", ["-NoProfile", "-Command", script], { encoding: "utf8" });
    const values = JSON.parse(raw);
    return (Array.isArray(values) ? values : [values]).map((p) => ({
      pid: Number(p.ProcessId), ppid: Number(p.ParentProcessId), rssBytes: Number(p.WorkingSetSize), cpuPercent: null,
      command: String(p.CommandLine || p.Name || ""), name: String(p.Name || ""),
    }));
  }
  if (process.platform === "darwin") {
    const raw = execFileSync("ps", ["-axo", "pid=,ppid=,rss=,%cpu=,comm="], { encoding: "utf8" });
    return raw.split("\n").flatMap((line) => {
      const match = line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+([\d.]+)\s+(.+)$/);
      return match ? [{ pid: Number(match[1]), ppid: Number(match[2]), rssBytes: Number(match[3]) * 1024, cpuPercent: Number(match[4]), command: match[5], name: match[5] }] : [];
    });
  }
  const raw = execFileSync("ps", ["-axo", "pid=,ppid=,rss=,%cpu=,comm="], { encoding: "utf8" });
  return raw.split("\n").flatMap((line) => {
    const match = line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+([\d.]+)\s+(.+)$/);
    return match ? [{ pid: Number(match[1]), ppid: Number(match[2]), rssBytes: Number(match[3]) * 1024, cpuPercent: Number(match[4]), command: match[5], name: match[5] }] : [];
  });
}

function selectTarget(processes) {
  const root = explicitRootPid
    ? processes.find((p) => p.pid === explicitRootPid)
    : processes.find((p) => /(^|\/)superior-teams(\.exe)?$/.test(p.command));
  if (!root) throw new Error("Não encontrei o processo superior-teams. Passe --pid=PID.");
  const selected = new Map([[root.pid, root]]);
  let changed = true;
  while (changed) {
    changed = false;
    for (const p of processes) {
      if (!selected.has(p.pid) && selected.has(p.ppid)) { selected.set(p.pid, p); changed = true; }
    }
  }
  for (const pid of explicitWebViewPids) {
    const process = processes.find((p) => p.pid === pid);
    if (process) selected.set(pid, process);
  }
  return { root, processes: [...selected.values()] };
}

const startedAt = Date.now();
const samples = [];
while (Date.now() - startedAt < durationSeconds * 1000) {
  const sampledAt = new Date().toISOString();
  const target = selectTarget(listProcesses());
  const rssBytes = target.processes.reduce((sum, p) => sum + p.rssBytes, 0);
  const sample = {
    sampledAt,
    label,
    platform: process.platform,
    rootPid: target.root.pid,
    processCount: target.processes.length,
    rssBytes,
    cpuPercent: target.processes.every((p) => p.cpuPercent == null) ? null : target.processes.reduce((sum, p) => sum + (p.cpuPercent ?? 0), 0),
    processes: target.processes.map(({ pid, ppid, rssBytes: residentBytes, cpuPercent, name }) => ({ pid, ppid, rssBytes: residentBytes, cpuPercent, name })),
    webViewAttribution: process.platform === "darwin" && explicitWebViewPids.length === 0
      ? "macOS WebKit XPC workers are launched by launchd; pass --webview-pids to include confirmed app workers."
      : explicitWebViewPids.length ? "Explicit WebView worker PIDs included; verify they belong to this app." : "Root process family included.",
  };
  samples.push(sample);
  appendFileSync(output, `${JSON.stringify(sample)}\n`);
  await new Promise((resolvePromise) => setTimeout(resolvePromise, intervalMs));
}
const values = samples.map((sample) => sample.rssBytes).sort((a, b) => a - b);
const percentile = (p) => values[Math.min(values.length - 1, Math.floor((values.length - 1) * p))] ?? 0;
console.log(JSON.stringify({
  output,
  label,
  durationSeconds: (Date.now() - startedAt) / 1000,
  sampleCount: samples.length,
  rssMiB: { min: +(percentile(0) / 1024 / 1024).toFixed(1), median: +(percentile(0.5) / 1024 / 1024).toFixed(1), p95: +(percentile(0.95) / 1024 / 1024).toFixed(1), max: +((values.at(-1) ?? 0) / 1024 / 1024).toFixed(1) },
  cpuPercentAverage: samples.every((sample) => sample.cpuPercent == null) ? null : +(samples.reduce((sum, sample) => sum + (sample.cpuPercent ?? 0), 0) / samples.length).toFixed(2),
  note: "RSS sums process working sets and can double-count shared pages. For cross-OS comparison, use the same process inclusion and scenario; use Instruments, Windows Performance Analyzer, or Linux perf for GPU/compositor and codec detail.",
}, null, 2));
