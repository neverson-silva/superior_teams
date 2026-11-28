import { useEffect, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import type { ChatStartupStatus } from "./chat-startup-sync";

export function ChatStartupSplash() {
  const [status, setStatus] = useState("Conectando ao Teams e preparando suas conversas…");
  const [syncFailed, setSyncFailed] = useState(false);

  useEffect(() => {
    let active = true;
    let receivedStatus = false;
    let unlisten: (() => void) | undefined;
    let handshakeTimer: number | undefined;
    void listen<ChatStartupStatus>("chat-startup-sync-status", ({ payload }) => {
      if (!active) return;
      receivedStatus = true;
      if (payload.status === "started") {
        setSyncFailed(false);
        setStatus(payload.message ?? "Atualizando sua lista de conversas…");
      } else if (payload.status === "progress" && payload.phase === "catalog") {
        setStatus(payload.catalogPages && payload.catalogPages > 1
          ? `Atualizando sua lista de conversas… (${payload.catalogPages} páginas)`
          : "Atualizando sua lista de conversas…");
      } else if (payload.status === "progress" && payload.phase === "messages") {
        setStatus(payload.total
          ? `Sincronizando conversas recentes… ${payload.completed ?? 0} de ${payload.total}`
          : "Finalizando a sincronização das conversas…");
      } else if (payload.status === "ready") {
        setStatus("Preparando sua janela de conversas…");
      } else if (payload.status === "degraded") {
        setSyncFailed(true);
        setStatus(payload.message ?? "Não foi possível sincronizar as conversas.");
      }
    }).then((dispose) => {
      unlisten = dispose;
      if (!active) {
        dispose();
        return;
      }
      void emit("chat-startup-splash-ready").catch(() => {});
      handshakeTimer = window.setInterval(() => {
        if (receivedStatus) {
          if (handshakeTimer !== undefined) window.clearInterval(handshakeTimer);
          handshakeTimer = undefined;
          return;
        }
        void emit("chat-startup-splash-ready").catch(() => {});
      }, 350);
    }).catch(() => {});
    return () => {
      active = false;
      unlisten?.();
      if (handshakeTimer !== undefined) window.clearInterval(handshakeTimer);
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
        <TeamsLikeMark />
        <h1 className="mb-0 mt-5 text-[26px] font-medium tracking-[-0.04em] text-startup-ink">Superior Teams</h1>
        {!syncFailed && <div className="mt-14 h-[6px] w-full max-w-[258px] overflow-hidden rounded-full bg-startup-lavender" aria-hidden="true">
          <div className="motion-safe:animate-startup-progress h-full w-[36%] rounded-full bg-gradient-to-r from-startup-brand to-startup-brand-soft" />
        </div>}
        <span className="mt-3 text-[11px] text-startup-ink/70" aria-live="polite">{status}</span>
        {syncFailed && <button
          type="button"
          className="mt-5 rounded-md border border-startup-ink/20 px-4 py-2 text-xs text-startup-ink transition-colors hover:bg-startup-ink/10 focus-visible:outline focus-visible:outline-2 focus-visible:outline-startup-brand"
          onClick={() => {
            setSyncFailed(false);
            setStatus("Tentando sincronizar suas conversas novamente…");
            void emit("chat-startup-retry").catch(() => {});
          }}
        >
          Tentar novamente
        </button>}
      </section>
    </main>
  );
}

function TeamsLikeMark() {
  return (
    <svg className="size-[104px]" viewBox="0 0 104 104" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">
      <circle cx="67" cy="21" r="16" className="fill-startup-brand-soft" />
      <circle cx="89" cy="33" r="12" className="fill-startup-brand" />
      <path d="M43 48c0-10 8-18 18-18h12c10 0 18 8 18 18v9H43v-9Z" className="fill-startup-brand" />
      <circle cx="31" cy="38" r="15" className="fill-startup-brand-soft" />
      <path d="M8 84c0-13 10-23 23-23s23 10 23 23v8H8v-8Z" className="fill-startup-brand-soft" />
      <rect x="27" y="42" width="57" height="52" rx="10" className="fill-startup-brand" />
      <path d="M40 55h31v7h-11v23h-9V62H40v-7Z" className="fill-text-on-accent" />
    </svg>
  );
}
