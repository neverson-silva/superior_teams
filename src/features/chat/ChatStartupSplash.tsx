import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { TeamsBrandMark } from "../../components/TeamsBrandMark";
import type { ChatStartupStatus } from "./chat-startup-sync";

export function ChatStartupSplash() {
  const [status, setStatus] = useState("Conectando ao Teams e preparando suas conversas…");
  const [syncFailed, setSyncFailed] = useState(false);
  const [reloadRequired, setReloadRequired] = useState(false);
  const [recoveryIssue, setRecoveryIssue] = useState("");
  const watchdogTimer = useRef<number | undefined>(undefined);

  function armWatchdog() {
    if (watchdogTimer.current !== undefined) window.clearTimeout(watchdogTimer.current);
    watchdogTimer.current = window.setTimeout(() => {
      setSyncFailed(true);
      setReloadRequired(true);
      setStatus("A janela principal parou de responder. Recarregue a inicialização para continuar.");
    }, 55_000);
  }

  useEffect(() => {
    let active = true;
    let receivedStatus = false;
    let unlisten: (() => void) | undefined;
    let handshakeTimer: number | undefined;
    // Start locally before either webview event listener is ready. If Tauri's
    // cross-window event bridge fails, the splash still transitions to recovery.
    armWatchdog();
    void listen<ChatStartupStatus>("chat-startup-sync-status", ({ payload }) => {
      if (!active) return;
      armWatchdog();
      receivedStatus = true;
      if (payload.status === "started") {
        setSyncFailed(false);
        setReloadRequired(false);
        setRecoveryIssue("");
        setStatus(payload.message ?? "Atualizando sua lista de conversas…");
      } else if (payload.status === "progress" && payload.phase === "catalog") {
        setSyncFailed(false);
        setReloadRequired(false);
        setRecoveryIssue("");
        setStatus(payload.catalogPages && payload.catalogPages > 1
          ? `Atualizando sua lista de conversas… (${payload.catalogPages} páginas)`
          : "Atualizando sua lista de conversas…");
      } else if (payload.status === "progress" && payload.phase === "messages") {
        setSyncFailed(false);
        setReloadRequired(false);
        setRecoveryIssue("");
        setStatus(payload.total
          ? `Sincronizando conversas recentes… ${payload.completed ?? 0} de ${payload.total}`
          : "Finalizando a sincronização das conversas…");
      } else if (payload.status === "ready") {
        setSyncFailed(false);
        setReloadRequired(false);
        setRecoveryIssue("");
        setStatus(payload.message ?? "Preparando sua janela de conversas…");
      } else if (payload.status === "degraded") {
        setSyncFailed(true);
        setReloadRequired(false);
        setStatus(payload.message ?? "Não foi possível sincronizar as conversas.");
      }
    }).then((dispose) => {
      unlisten = dispose;
      if (!active) {
        dispose();
        return;
      }
      armWatchdog();
      void emit("chat-startup-splash-ready").catch(() => {});
      handshakeTimer = window.setInterval(() => {
        if (receivedStatus) {
          if (handshakeTimer !== undefined) window.clearInterval(handshakeTimer);
          handshakeTimer = undefined;
          return;
        }
        void emit("chat-startup-splash-ready").catch(() => {});
      }, 350);
    }).catch((error) => {
      if (!active) return;
      setSyncFailed(true);
      setReloadRequired(true);
      setStatus("Não foi possível acompanhar a inicialização da janela principal.");
      setRecoveryIssue(error instanceof Error ? error.message : String(error));
    });
    return () => {
      active = false;
      unlisten?.();
      if (handshakeTimer !== undefined) window.clearInterval(handshakeTimer);
      if (watchdogTimer.current !== undefined) window.clearTimeout(watchdogTimer.current);
    };
  }, []);

  return (
    <main
      className="relative flex h-dvh min-h-0 w-full select-none items-center justify-center overflow-hidden rounded-[inherit] bg-gradient-to-br from-startup-canvas via-startup-canvas to-startup-lavender text-startup-ink"
      role="status"
      aria-live="polite"
      aria-label="Carregando mensagens"
    >
      <div className="pointer-events-none absolute inset-0 overflow-hidden" aria-hidden="true">
        <div className="absolute -left-[270px] -top-[310px] size-[570px] rounded-full bg-startup-orb" />
        <div className="absolute -left-[245px] -top-[295px] size-[505px] rounded-full border-[58px] border-startup-orb-soft opacity-75" />
        <div className="absolute -bottom-[365px] -right-[310px] size-[650px] rounded-full bg-startup-orb-soft" />
        <div className="absolute -bottom-[350px] -right-[295px] size-[580px] rounded-full border-[62px] border-startup-orb opacity-75" />
      </div>

      <section className="motion-safe:animate-startup-fade-in relative z-10 flex w-full flex-col items-center px-10 text-center">
        <TeamsBrandMark className="size-[104px]" />
        <h1 className="mb-0 mt-5 text-[26px] font-medium tracking-[-0.04em] text-startup-ink">Superior Teams</h1>
        {!syncFailed && <div className="mt-14 h-[6px] w-full max-w-[258px] overflow-hidden rounded-full bg-startup-lavender" aria-hidden="true">
          <div className="motion-safe:animate-startup-progress h-full w-[36%] rounded-full bg-gradient-to-r from-startup-brand to-startup-brand-soft" />
        </div>}
        <span className="mt-3 text-[11px] text-startup-ink/70" aria-live="polite">{status}</span>
        {recoveryIssue && <span className="mt-2 max-w-xs text-[10px] text-red-700" role="alert">{recoveryIssue}</span>}
        {syncFailed && <button
          type="button"
          className="mt-5 rounded-md border border-startup-ink/20 px-4 py-2 text-xs text-startup-ink transition-colors hover:bg-startup-ink/10 focus-visible:outline focus-visible:outline-2 focus-visible:outline-startup-brand"
          onClick={() => {
            setSyncFailed(false);
            setRecoveryIssue("");
            if (reloadRequired) {
              setStatus("Recarregando a janela de conversas…");
              armWatchdog();
              void invoke("reload_startup_window").catch((error) => {
                setSyncFailed(true);
                setReloadRequired(true);
                setRecoveryIssue(error instanceof Error ? error.message : "Não foi possível recarregar a janela.");
              });
              return;
            }
            setStatus("Tentando sincronizar suas conversas novamente…");
            armWatchdog();
            void emit("chat-startup-retry").catch((error) => {
              setSyncFailed(true);
              setReloadRequired(true);
              setRecoveryIssue(error instanceof Error ? error.message : "Não foi possível solicitar uma nova tentativa.");
            });
          }}
        >
          {reloadRequired ? "Recarregar janela" : "Tentar novamente"}
        </button>}
      </section>
    </main>
  );
}
