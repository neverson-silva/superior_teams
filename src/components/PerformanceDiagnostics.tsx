import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, Copy, Gauge, MemoryStick, X } from "lucide-react";
import { readChatOpenMetrics } from "../features/chat/chat-open-metrics";
import { readStartupTimeline } from "../features/chat/startup-metrics";
import { readMessageImageLoadStats } from "../lib/message-media";

type MessageCacheStats = {
  budgetBytes: number;
  usedBytes: number;
  entries: number;
  hits: number;
  misses: number;
  evictions: number;
  skippedOversize: number;
};

type FrameSample = { fps: number; p95FrameMs: number; droppedPercent: number };
type MessageSyncStats = { remotePageRequests: number; chatCatalogPageRequests: number; freshSyncSkips: number; duplicateSyncSkips: number };
type MediaStats = {
  storage: { resources: number; pending: number; failed: number; bytes: number; queuedMessages: number; backfillComplete: boolean; backfillCursor: number };
  persistentHits: number;
  misses: number;
  corrupted: number;
  downloads: number;
  deduplicated: number;
  retries: number;
  localReadMicros: number;
  persistMicros: number;
};

function readWebViewCapabilities() {
  const canvas = document.createElement("canvas");
  const gl = canvas.getContext("webgl2") ?? canvas.getContext("webgl");
  const extension = gl?.getExtension("WEBGL_debug_renderer_info") as {
    UNMASKED_RENDERER_WEBGL?: number;
    UNMASKED_VENDOR_WEBGL?: number;
  } | null;
  const webglVendor = extension?.UNMASKED_VENDOR_WEBGL ? gl?.getParameter(extension.UNMASKED_VENDOR_WEBGL) : null;
  const webglRenderer = extension?.UNMASKED_RENDERER_WEBGL ? gl?.getParameter(extension.UNMASKED_RENDERER_WEBGL) : null;
  const loseContext = gl?.getExtension("WEBGL_lose_context") as { loseContext?: () => void } | null;
  loseContext?.loseContext?.();
  const performanceMemory = (performance as Performance & { memory?: { usedJSHeapSize: number; totalJSHeapSize: number; jsHeapSizeLimit: number } }).memory;
  const userAgent = navigator.userAgent;
  const platform = navigator.platform;
  const runtime = /Mac|iPhone|iPad/.test(platform) ? "WKWebView/WebKit"
    : /Win/.test(platform) ? "WebView2/Chromium"
      : /Linux/.test(platform) ? "WebKitGTK"
        : /Edg\//.test(userAgent) ? "WebView2/Chromium"
          : "WebView não identificado";
  return {
    runtime,
    userAgent,
    platform,
    webgl: Boolean(gl),
    webglVendor,
    webglRenderer,
    webgpu: Boolean((navigator as Navigator & { gpu?: unknown }).gpu),
    mediaDevices: Boolean(navigator.mediaDevices?.getUserMedia),
    peerConnection: typeof RTCPeerConnection !== "undefined",
    jsHeap: performanceMemory ? {
      usedBytes: performanceMemory.usedJSHeapSize,
      totalBytes: performanceMemory.totalJSHeapSize,
      limitBytes: performanceMemory.jsHeapSizeLimit,
    } : null,
  };
}

function formatMiB(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MiB`;
}

export function PerformanceDiagnostics() {
  const [open, setOpen] = useState(false);
  const [frameSample, setFrameSample] = useState<FrameSample | null>(null);
  const [cache, setCache] = useState<MessageCacheStats | null>(null);
  const [syncStats, setSyncStats] = useState<MessageSyncStats | null>(null);
  const [mediaStats, setMediaStats] = useState<MediaStats | null>(null);
  const [chatOpenMetrics, setChatOpenMetrics] = useState(readChatOpenMetrics);
  const [startupTimeline, setStartupTimeline] = useState(readStartupTimeline);
  const [copyLabel, setCopyLabel] = useState("Copiar relatório");
  const webView = useMemo(readWebViewCapabilities, [open]);

  useEffect(() => {
    const toggle = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === "p") {
        event.preventDefault();
        setOpen((current) => !current);
      }
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("keydown", toggle, true);
    return () => document.removeEventListener("keydown", toggle, true);
  }, []);

  useEffect(() => {
    if (!open) return;
    let active = true;
    let raf = 0;
    let previous = performance.now();
    let windowStart = previous;
    let frames = 0;
    let intervals: number[] = [];
    const tick = (now: number) => {
      if (!active) return;
      const delta = now - previous;
      previous = now;
      frames += 1;
      if (delta > 0 && delta < 1000) intervals.push(delta);
      if (now - windowStart >= 1000) {
        const sorted = [...intervals].sort((a, b) => a - b);
        const p95 = sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * 0.95))] ?? 0;
        const elapsed = now - windowStart;
        const fps = frames * 1000 / elapsed;
        setFrameSample({
          fps: Math.round(fps * 10) / 10,
          p95FrameMs: Math.round(p95 * 10) / 10,
          droppedPercent: Math.round((intervals.filter((frame) => frame > 1000 / 50).length / Math.max(1, intervals.length)) * 100),
        });
        frames = 0;
        intervals = [];
        windowStart = now;
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    const updateChatMetrics = () => setChatOpenMetrics(readChatOpenMetrics());
    const updateStartupMetrics = () => setStartupTimeline(readStartupTimeline());
    updateStartupMetrics();
    window.addEventListener("superior-teams-chat-open-metric", updateChatMetrics);
    window.addEventListener("superior-teams-startup-metric", updateStartupMetrics);
    const interval = window.setInterval(() => {
      void invoke<MessageCacheStats>("get_message_cache_stats").then((stats) => { if (active) setCache(stats); }).catch(() => {});
      void invoke<MessageSyncStats>("get_message_sync_stats").then((stats) => { if (active) setSyncStats(stats); }).catch(() => {});
      void invoke<MediaStats>("get_message_media_stats").then((stats) => { if (active) setMediaStats(stats); }).catch(() => {});
    }, 2000);
    return () => {
      active = false;
      cancelAnimationFrame(raf);
      clearInterval(interval);
      window.removeEventListener("superior-teams-chat-open-metric", updateChatMetrics);
      window.removeEventListener("superior-teams-startup-metric", updateStartupMetrics);
    };
  }, [open]);

  const copyReport = useCallback(async () => {
    const report = {
      capturedAt: new Date().toISOString(),
      frameSample,
      webView: readWebViewCapabilities(),
      messageCache: cache,
      chatOpen: chatOpenMetrics,
      startup: startupTimeline,
      messageSync: syncStats,
      messageMedia: mediaStats,
      messageImageLoad: readMessageImageLoadStats(),
      note: "WebGL capability does not prove the native compositor is hardware accelerated. Use the platform profiler for GPU, process memory and video decode/encode measurements.",
    };
    try {
      await navigator.clipboard.writeText(JSON.stringify(report, null, 2));
      setCopyLabel("Relatório copiado");
      window.setTimeout(() => setCopyLabel("Copiar relatório"), 1600);
    } catch {
      setCopyLabel("Clipboard indisponível");
    }
  }, [cache, chatOpenMetrics, frameSample, mediaStats, startupTimeline, syncStats]);

  return open ? <aside className="fixed bottom-4 right-4 z-[100] w-[min(390px,calc(100vw-2rem))] rounded-xl border border-line bg-surface-1 p-4 text-app-text shadow-xl" aria-label="Diagnóstico de performance">
    <header className="mb-3 flex items-center justify-between">
      <h2 className="m-0 flex items-center gap-2 text-sm font-semibold"><Activity size={16} /> Performance</h2>
      <div className="flex items-center gap-1">
        <button className="inline-flex h-8 items-center gap-1.5 rounded-md border border-line bg-surface-2 px-2 text-xs hover:bg-surface-3" type="button" onClick={() => void copyReport()}><Copy size={13} /> {copyLabel}</button>
        <button className="inline-flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2" type="button" aria-label="Fechar diagnóstico" onClick={() => setOpen(false)}><X size={15} /></button>
      </div>
    </header>
    <section className="grid grid-cols-2 gap-2 text-xs">
      <div className="rounded-lg bg-surface-2 p-2"><span className="flex items-center gap-1 text-muted"><Gauge size={13} /> FPS (janela 1s)</span><b className="mt-1 block text-base">{frameSample?.fps ?? "—"}</b><span className="text-muted">p95 {frameSample ? `${frameSample.p95FrameMs} ms` : "—"} · frames lentos {frameSample ? `${frameSample.droppedPercent}%` : "—"}</span></div>
      <div className="rounded-lg bg-surface-2 p-2"><span className="flex items-center gap-1 text-muted"><MemoryStick size={13} /> Cache de mensagens</span><b className="mt-1 block text-base">{cache ? formatMiB(cache.usedBytes) : "—"}</b><span className="text-muted">de {cache ? formatMiB(cache.budgetBytes) : "—"} · {cache?.entries ?? 0} registros · {cache?.evictions ?? 0} evicções</span></div>
    </section>
    <section className="mt-2 grid grid-cols-2 gap-2 text-xs">
      <div className="rounded-lg bg-surface-2 p-2"><span className="text-muted">Clique → render local</span><b className="mt-1 block text-base">p50 {chatOpenMetrics.p50Ms == null ? "—" : `${chatOpenMetrics.p50Ms} ms`}</b><span className="text-muted">p95 {chatOpenMetrics.p95Ms == null ? "—" : `${chatOpenMetrics.p95Ms} ms`} · {chatOpenMetrics.samples} aberturas</span></div>
      <div className="rounded-lg bg-surface-2 p-2"><span className="text-muted">Sync de mensagens</span><b className="mt-1 block text-base">{syncStats?.remotePageRequests ?? "—"} páginas remotas</b><span className="text-muted">{syncStats?.chatCatalogPageRequests ?? 0} páginas do catálogo · {syncStats?.freshSyncSkips ?? 0} pulos por checkpoint · {syncStats?.duplicateSyncSkips ?? 0} duplicadas</span></div>
    </section>
    <section className="mt-2 rounded-lg bg-surface-2 p-2 text-xs">
      <span className="text-muted">Inicialização ({startupTimeline?.reason ?? "—"})</span>
      <b className="mt-1 block text-base">
        {startupTimeline?.firstVisibleFrameMs == null ? "Em andamento" : `${startupTimeline.firstVisibleFrameMs} ms até o primeiro frame`}
      </b>
      <span className="text-muted">
        sessão {startupTimeline?.sessionReadyMs ?? "—"} ms · cache {startupTimeline?.localSnapshotReadyMs ?? "—"} ms
        {startupTimeline?.localSnapshotDegradedMs != null ? " (degradado)" : ""} ·
        seções {startupTimeline?.sectionsCacheReadyMs ?? "—"} ms · presença local {startupTimeline?.presenceCacheAppliedMs ?? "—"} ms ·
        presença inicial {startupTimeline?.presenceInitialReadyMs != null
          ? `${startupTimeline.presenceInitialReadyMs} ms`
          : startupTimeline?.presenceInitialTimeoutMs != null
            ? `limite de espera (${startupTimeline.presenceInitialTimeoutMs} ms)`
            : startupTimeline?.presenceInitialDegradedMs != null ? "indisponível" : "—"} ·
        sync remota iniciada {startupTimeline?.remoteSyncStartedMs ?? "—"} ms · DOM {startupTimeline?.mainDomCommittedMs ?? "—"} ms ·
        janela {startupTimeline?.nativeWindowPresentedMs ?? "—"} ms · primeiro frame {startupTimeline?.firstVisibleFrameMs ?? "—"} ms ·
        splash fechada {startupTimeline?.splashClosedMs ?? "—"} ms
      </span>
    </section>
    <section className="mt-3 space-y-1 text-[11px] text-muted">
      {mediaStats && <div>Mídias em disco: {mediaStats.storage.resources} · {formatMiB(mediaStats.storage.bytes)} · {mediaStats.storage.pending} pendentes · {mediaStats.persistentHits} leituras locais · {mediaStats.downloads} downloads</div>}
      {mediaStats && <div>Montagem → imagem carregada: p95 {readMessageImageLoadStats().p95MountToLoadMs ?? "—"} ms · {readMessageImageLoadStats().samples} amostras</div>}
      <div>WebView: <b className="text-app-text">{webView.runtime}</b></div>
      <div>Plataforma: <b className="text-app-text">{webView.platform}</b> · WebGL {webView.webgl ? "disponível" : "indisponível"} · WebGPU {webView.webgpu ? "disponível" : "indisponível"}</div>
      <div className="break-all">GPU via WebGL: <b className="text-app-text">{webView.webglRenderer ?? "renderer não exposto pelo WebView"}</b></div>
      <div>Câmera/mídia: {webView.mediaDevices ? "disponível" : "indisponível"} · WebRTC: {webView.peerConnection ? "disponível" : "indisponível"}</div>
      <div>Heap JS: {webView.jsHeap ? `${formatMiB(webView.jsHeap.usedBytes)} usados / ${formatMiB(webView.jsHeap.totalBytes)} alocados` : "não exposto por este WebView"}</div>
      <div>Abertura mais recente: {chatOpenMetrics.last ? `${chatOpenMetrics.last.elapsedMs} ms · ${chatOpenMetrics.last.renderedMessages} mensagens locais na janela · ${chatOpenMetrics.last.remoteMessagePageRequestsDuringOpen ?? "indisponível"} páginas remotas de mensagens durante a navegação` : "abra um chat para medir"}</div>
      <p className="mb-0 mt-2 border-t border-line pt-2">FPS mede apresentação do frame no WebView, não o FPS de vídeo. RAM/GPU nativas devem ser coletadas pelo profiler do sistema.</p>
      <p className="m-0">Atalho: {navigator.platform.includes("Mac") ? "⌘" : "Ctrl"}+Shift+P</p>
    </section>
  </aside> : null;
}
