export function resolveCurrentTeamsUserId(profileId: string, sessionUserId: string) {
  return profileId.trim() || sessionUserId.trim();
}

export function canUseCachedAccountIdentity(
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous",
  profileCacheSafe: boolean,
) {
  return profileCacheSafe && (authStatus === "authenticated" || authStatus === "needs-attention");
}

/** Keep account-scoped local identity available while the same account reauthenticates. */
export function shouldRetainAccountCacheDuringSignIn(
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous",
  profileCacheSafe: boolean,
) {
  return canUseCachedAccountIdentity(authStatus, profileCacheSafe);
}

export function shouldShowAccountPresenceIndicator(
  userId: string,
  authStatus: "checking" | "authenticated" | "needs-attention" | "anonymous",
  profileCacheSafe: boolean,
) {
  return Boolean(userId.trim()) && canUseCachedAccountIdentity(authStatus, profileCacheSafe);
}
