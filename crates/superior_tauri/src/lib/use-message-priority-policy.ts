import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export type MessagePriorityPolicy = "loading" | "allowed" | "denied" | "unknown";

export function useMessagePriorityPolicy(enabled: boolean): MessagePriorityPolicy {
  const [policy, setPolicy] = useState<MessagePriorityPolicy>("loading");

  useEffect(() => {
    if (!enabled) {
      setPolicy("loading");
      return;
    }

    let active = true;
    setPolicy("loading");
    void invoke<boolean>("allow_priority_messages").then(
      (allowed) => { if (active) setPolicy(allowed ? "allowed" : "denied"); },
      () => { if (active) setPolicy("unknown"); },
    );
    return () => { active = false; };
  }, [enabled]);

  return policy;
}
