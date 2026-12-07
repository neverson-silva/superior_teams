import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";

import { StartupExperience } from "../auth/StartupExperience";
import type { ChatStartupStatus } from "./chat-startup-sync";

const INITIAL_STATUS: ChatStartupStatus = { status: "started", stage: "restoring-session" };

export function ChatStartupSplash() {
  const { t } = useLocale();
  const [progress, setProgress] = useState<ChatStartupStatus>(INITIAL_STATUS);
  const [syncFailed, setSyncFailed] = useState(false);
  const [reloadRequired, setReloadRequired] = useState(false);
  const [issueCode, setIssueCode] = useState<string | null>(null);
  const watchdogTimer = useRef<number | undefined>(undefined);


  function armWatchdog() {
    if (watchdogTimer.current !== undefined) window.clearTimeout(watchdogTimer.current);
    watchdogTimer.current = window.setTimeout(() => {
      setSyncFailed(true);
      setReloadRequired(true);
      setIssueCode("startup_sync_timeout");
      setProgress({ status: "degraded", stage: "startup-timeout", issueCode: "startup_sync_timeout" });
    }, 55_000);
  }

  useEffect(() => {
    let active = true;
    let receivedStatus = false;
    let unlisten: (() => void) | undefined;
    let handshakeTimer: number | undefined;
    armWatchdog();
    void listen<ChatStartupStatus>("chat-startup-sync-status", ({ payload }) => {
      if (!active) return;
      armWatchdog();
      receivedStatus = true;
      setProgress(payload);
      setSyncFailed(payload.status === "degraded");
      setReloadRequired(false);
      setIssueCode(payload.status === "degraded" ? payload.issueCode ?? null : null);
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
    }).catch(() => {
      if (!active) return;
      setSyncFailed(true);
      setReloadRequired(true);
      setIssueCode("splash_event_failure");
      setProgress({ status: "degraded", stage: "startup-error", issueCode: "splash_event_failure" });
    });
    return () => {
      active = false;
      unlisten?.();
      if (handshakeTimer !== undefined) window.clearInterval(handshakeTimer);
      if (watchdogTimer.current !== undefined) window.clearTimeout(watchdogTimer.current);
    };
  }, []);

  const retry = () => {
    setSyncFailed(false);
    setIssueCode(null);
    setProgress({ status: "started", stage: "retrying" });
    armWatchdog();
    if (reloadRequired) {
      void invoke("reload_startup_window").catch(() => {
        setSyncFailed(true);
        setReloadRequired(true);
        setIssueCode("splash_event_failure");
      });
      return;
    }
    void emit("chat-startup-retry").catch(() => {
      setSyncFailed(true);
      setReloadRequired(true);
      setIssueCode("splash_event_failure");
    });
  };

  return (
    <StartupExperience
      mode="splash"
      progress={progress}
      issueCode={syncFailed ? issueCode : null}
      actionLabel={reloadRequired ? t("startup.reload") : t("startup.retry")}
      onAction={retry}
    />
  );
}
