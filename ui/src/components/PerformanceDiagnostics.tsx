import { useLocale } from "../i18n/LocaleProvider";
import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CopyRegular, DismissRegular, GaugeRegular, PulseRegular, RamRegular } from "@fluentui/react-icons";
import { readChatOpenMetrics } from "../features/chat/chat-open-metrics";
import { readStartupTimeline } from "../features/chat/startup-metrics";
import { readMessageImageLoadStats } from "../lib/message-media";
import { dayjs } from "../lib/date-time";
import type { AppLocale } from "../i18n/locale";
import { formatNumber } from "../i18n/format";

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

function readWebViewCapabilities(unknownRuntimeLabel: string) {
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
          : unknownRuntimeLabel;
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

function formatMiB(bytes: number, locale: AppLocale) {
  return `${formatNumber(bytes / 1024 / 1024, { minimumFractionDigits: 1, maximumFractionDigits: 1 }, locale)} MiB`;
}

export function PerformanceDiagnostics() {
  const { t, locale } = useLocale();
  const imageLoadStats = readMessageImageLoadStats();

  const [open, setOpen] = useState(false);
  const [frameSample, setFrameSample] = useState<FrameSample | null>(null);
  const [cache, setCache] = useState<MessageCacheStats | null>(null);
  const [syncStats, setSyncStats] = useState<MessageSyncStats | null>(null);
  const [mediaStats, setMediaStats] = useState<MediaStats | null>(null);
  const [chatOpenMetrics, setChatOpenMetrics] = useState(readChatOpenMetrics);
  const [startupTimeline, setStartupTimeline] = useState(readStartupTimeline);
  const [copyStatus, setCopyStatus] = useState<"idle" | "copied" | "unavailable">("idle");
  const copyLabel = copyStatus === "copied" ? t("performance-diagnostics.copied") : copyStatus === "unavailable" ? t("performance-diagnostics.clipboardUnavailable") : t("performance-diagnostics.copyReport");
  const webView = useMemo(() => readWebViewCapabilities(t("performance-diagnostics.runtimeUnknown")), [open, t("performance-diagnostics.runtimeUnknown")]);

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
      capturedAt: dayjs.utc().toISOString(),
      frameSample,
      webView: readWebViewCapabilities(t("performance-diagnostics.runtimeUnknown")),
      messageCache: cache,
      chatOpen: chatOpenMetrics,
      startup: startupTimeline,
      messageSync: syncStats,
      messageMedia: mediaStats,
      messageImageLoad: readMessageImageLoadStats(),
      note: t("performance-diagnostics.systemProfilerNote"),
    };
    try {
      await navigator.clipboard.writeText(JSON.stringify(report, null, 2));
      setCopyStatus("copied");
      window.setTimeout(() => setCopyStatus("idle"), 1600);
    } catch {
      setCopyStatus("unavailable");
    }
  }, [cache, chatOpenMetrics, frameSample, mediaStats, startupTimeline, syncStats, t("performance-diagnostics.systemProfilerNote"), webView]);

  return open ? <aside className="fixed bottom-4 right-4 z-[100] w-[min(390px,calc(100vw-2rem))] rounded-xl border border-line bg-surface-1 p-4 text-app-text shadow-xl" aria-label={t("performance-diagnostics.label")}>
    <header className="mb-3 flex items-center justify-between">
      <h2 className="m-0 flex items-center gap-2 text-sm font-semibold"><PulseRegular fontSize={16} /> {t("performance-diagnostics.performance")}</h2>
      <div className="flex items-center gap-1">
        <button className="inline-flex h-8 items-center gap-1.5 rounded-md border border-line bg-surface-2 px-2 text-xs hover:bg-surface-3" type="button" onClick={() => void copyReport()}><CopyRegular fontSize={13} /> {copyLabel}</button>
        <button className="inline-flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2" type="button" aria-label={t("performance-diagnostics.close")} onClick={() => setOpen(false)}><DismissRegular fontSize={15} /></button>
      </div>
    </header>
    <section className="grid grid-cols-2 gap-2 text-xs">
      <div className="rounded-lg bg-surface-2 p-2"><span className="flex items-center gap-1 text-muted"><GaugeRegular fontSize={13} /> {t("performance-diagnostics.fpsWindow")}</span><b className="mt-1 block text-base">{frameSample?.fps ?? "—"}</b><span className="text-muted">p95 {frameSample ? `${frameSample.p95FrameMs} ms` : "—"} · {t("performance-diagnostics.slowFrames")} {frameSample ? `${frameSample.droppedPercent}%` : "—"}</span></div>
      <div className="rounded-lg bg-surface-2 p-2"><span className="flex items-center gap-1 text-muted"><RamRegular fontSize={13} /> {t("performance-diagnostics.messageCache")}</span><b className="mt-1 block text-base">{cache ? formatMiB(cache.usedBytes, locale) : "—"}</b><span className="text-muted">{t("performance-diagnostics.of")} {cache ? formatMiB(cache.budgetBytes, locale) : "—"} · {formatNumber(cache?.entries ?? 0, undefined, locale)} {t("performance-diagnostics.records")} · {formatNumber(cache?.evictions ?? 0, undefined, locale)} {t("performance-diagnostics.evictions")}</span></div>
    </section>
    <section className="mt-2 grid grid-cols-2 gap-2 text-xs">
      <div className="rounded-lg bg-surface-2 p-2"><span className="text-muted">{t("performance-diagnostics.clickToRender")}</span><b className="mt-1 block text-base">p50 {chatOpenMetrics.p50Ms == null ? "—" : `${chatOpenMetrics.p50Ms} ms`}</b><span className="text-muted">p95 {chatOpenMetrics.p95Ms == null ? "—" : `${chatOpenMetrics.p95Ms} ms`} · {chatOpenMetrics.samples} {t("performance-diagnostics.openings")}</span></div>
      <div className="rounded-lg bg-surface-2 p-2"><span className="text-muted">{t("performance-diagnostics.messageSync")}</span><b className="mt-1 block text-base">{syncStats?.remotePageRequests ?? "—"} {t("performance-diagnostics.remotePages")}</b><span className="text-muted">{syncStats?.chatCatalogPageRequests ?? 0} {t("performance-diagnostics.catalogPages")} · {syncStats?.freshSyncSkips ?? 0} {t("performance-diagnostics.checkpointSkips")} · {syncStats?.duplicateSyncSkips ?? 0} {t("performance-diagnostics.duplicates")}</span></div>
    </section>
    <section className="mt-2 rounded-lg bg-surface-2 p-2 text-xs">
      <span className="text-muted">{t("performance-diagnostics.startup")} ({startupTimeline?.reason ?? "—"})</span>
      <b className="mt-1 block text-base">
        {startupTimeline?.firstVisibleFrameMs == null ? t("performance-diagnostics.inProgress") : `${startupTimeline.firstVisibleFrameMs} ms ${t("performance-diagnostics.toFirstFrame")}`}
      </b>
      <span className="text-muted">
        {t("performance-diagnostics.session")} {startupTimeline?.sessionReadyMs ?? "—"} ms · {t("performance-diagnostics.cache")} {startupTimeline?.localSnapshotReadyMs ?? "—"} ms
        {startupTimeline?.localSnapshotDegradedMs != null ? ` (${t("performance-diagnostics.degraded")})` : ""} ·
        {t("performance-diagnostics.sections")} {startupTimeline?.sectionsCacheReadyMs ?? "—"} ms · {t("performance-diagnostics.localPresence")} {startupTimeline?.presenceCacheAppliedMs ?? "—"} ms ·
        {t("performance-diagnostics.initialPresence")} {startupTimeline?.presenceInitialReadyMs != null
          ? `${startupTimeline.presenceInitialReadyMs} ms`
          : startupTimeline?.presenceInitialTimeoutMs != null
            ? `${t("performance-diagnostics.waitLimit")} (${startupTimeline.presenceInitialTimeoutMs} ms)`
            : startupTimeline?.presenceInitialDegradedMs != null ? t("performance-diagnostics.unavailable") : "—"} ·
        {t("performance-diagnostics.remoteSyncStarted")} {startupTimeline?.remoteSyncStartedMs ?? "—"} ms · {t("performance-diagnostics.dom")} {startupTimeline?.mainDomCommittedMs ?? "—"} ms ·
        {t("performance-diagnostics.window")} {startupTimeline?.nativeWindowPresentedMs ?? "—"} ms · {t("performance-diagnostics.firstFrame")} {startupTimeline?.firstVisibleFrameMs ?? "—"} ms ·
        {t("performance-diagnostics.splashClosed")} {startupTimeline?.splashClosedMs ?? "—"} ms
      </span>
    </section>
    <section className="mt-3 space-y-1 text-[11px] text-muted">
      {mediaStats && <div>{t("performance-diagnostics.diskMedia")}: {formatNumber(mediaStats.storage.resources, undefined, locale)} · {formatMiB(mediaStats.storage.bytes, locale)} · {formatNumber(mediaStats.storage.pending, undefined, locale)} {t("performance-diagnostics.pending")} · {formatNumber(mediaStats.persistentHits, undefined, locale)} {t("performance-diagnostics.localReads")} · {formatNumber(mediaStats.downloads, undefined, locale)} {t("performance-diagnostics.downloads")}</div>}
      {mediaStats && <div>{t("performance-diagnostics.imageLoad")}: p95 {imageLoadStats.p95MountToLoadMs == null ? "—" : `${formatNumber(imageLoadStats.p95MountToLoadMs, undefined, locale)} ms`} · {formatNumber(imageLoadStats.samples, undefined, locale)} {t("performance-diagnostics.samples")}</div>}
      <div>{t("performance-diagnostics.webView")}: <b className="text-app-text">{webView.runtime}</b></div>
      <div>{t("performance-diagnostics.platform")}: <b className="text-app-text">{webView.platform}</b> · WebGL {webView.webgl ? t("performance-diagnostics.available") : t("performance-diagnostics.notAvailable")} · WebGPU {webView.webgpu ? t("performance-diagnostics.available") : t("performance-diagnostics.notAvailable")}</div>
      <div className="break-all">{t("performance-diagnostics.webglGpu")}: <b className="text-app-text">{webView.webglRenderer ?? t("performance-diagnostics.rendererNotExposed")}</b></div>
      <div>{t("performance-diagnostics.cameraMedia")}: {webView.mediaDevices ? t("performance-diagnostics.available") : t("performance-diagnostics.notAvailable")} · {t("performance-diagnostics.webRtc")}: {webView.peerConnection ? t("performance-diagnostics.available") : t("performance-diagnostics.notAvailable")}</div>
      <div>{t("performance-diagnostics.jsHeap")}: {webView.jsHeap ? `${formatMiB(webView.jsHeap.usedBytes, locale)} ${t("performance-diagnostics.used")} / ${formatMiB(webView.jsHeap.totalBytes, locale)} ${t("performance-diagnostics.allocated")}` : t("performance-diagnostics.notExposed")}</div>
      <div>{t("performance-diagnostics.latestOpen")}: {chatOpenMetrics.last ? `${chatOpenMetrics.last.elapsedMs} ms · ${chatOpenMetrics.last.renderedMessages} ${t("performance-diagnostics.localMessagesInWindow")} · ${chatOpenMetrics.last.remoteMessagePageRequestsDuringOpen ?? "—"} ${t("performance-diagnostics.remotePagesDuringNavigation")}` : t("performance-diagnostics.openChatToMeasure")}</div>
      <p className="mb-0 mt-2 border-t border-line pt-2">{t("performance-diagnostics.fpsNote")} {t("performance-diagnostics.systemProfilerNote")}</p>
      <p className="m-0">{t("performance-diagnostics.shortcut")}: {navigator.platform.includes("Mac") ? "⌘" : "Ctrl"}+Shift+P</p>
    </section>
  </aside> : null;
}
