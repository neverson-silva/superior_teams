import { useEffect, useState } from "react";
import { useAuthStore } from "../../stores/auth.store";
import { loadDisplayUserId } from "./chat-avatars";
import { canUseCachedAccountIdentity, resolveCurrentTeamsUserId } from "../../lib/account-identity";

/**
 * Resolve the Teams user key from the verified Graph profile when available,
 * then from the already account-scoped local Teams session cache. Several
 * useful UI paths (own avatar, presence, participant filtering) do not need
 * optional Graph profile fields such as mail or displayName.
 */
export function useCurrentTeamsUserId() {
  const profileId = useAuthStore((state) => state.currentUserProfile?.id ?? "");
  const authStatus = useAuthStore((state) => state.status);
  const profileCacheSafe = useAuthStore((state) => state.profileCacheSafe);
  const [sessionUserId, setSessionUserId] = useState("");

  useEffect(() => {
    if (profileId) {
      setSessionUserId(profileId);
      return;
    }
    if (!canUseCachedAccountIdentity(authStatus, profileCacheSafe)) {
      setSessionUserId("");
      return;
    }
    let active = true;
    void loadDisplayUserId().then((userId) => {
      if (active) setSessionUserId(userId);
    });
    return () => { active = false; };
  }, [authStatus, profileCacheSafe, profileId]);

  return resolveCurrentTeamsUserId(profileId, sessionUserId);
}
