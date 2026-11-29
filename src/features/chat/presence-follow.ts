type FollowedPerson = { userId: string; displayName: string };

const normalize = (value: string) => value.trim().replace(/^8:orgid:/i, "").toLowerCase();
const storageKey = (accountId: string) => `superior-teams:availability-follows:${normalize(accountId)}`;

function read(accountId: string): FollowedPerson[] {
  if (!accountId || typeof window === "undefined") return [];
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(storageKey(accountId)) ?? "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed.flatMap((entry): FollowedPerson[] => {
      if (!entry || typeof entry !== "object") return [];
      const value = entry as Partial<FollowedPerson>;
      if (typeof value.userId !== "string" || !normalize(value.userId)) return [];
      return [{ userId: value.userId, displayName: typeof value.displayName === "string" ? value.displayName.trim() : "" }];
    });
  } catch {
    return [];
  }
}

export function isAvailabilityFollowed(accountId: string, userId: string) {
  const target = normalize(userId);
  return Boolean(target && read(accountId).some((person) => normalize(person.userId) === target));
}

export function availabilityFollowIds(accountId: string) {
  return read(accountId).map((person) => normalize(person.userId)).filter(Boolean);
}

export function availabilityFollowName(accountId: string, userId: string) {
  const target = normalize(userId);
  return read(accountId).find((person) => normalize(person.userId) === target)?.displayName ?? "";
}

export function setAvailabilityFollow(accountId: string, person: FollowedPerson, followed: boolean) {
  if (!accountId || !person.userId.trim() || typeof window === "undefined") return false;
  const target = normalize(person.userId);
  const current = read(accountId).filter((entry) => normalize(entry.userId) !== target);
  if (followed) current.push({ userId: person.userId.trim(), displayName: person.displayName.trim() });
  try {
    window.localStorage.setItem(storageKey(accountId), JSON.stringify(current));
    return true;
  } catch {
    return false;
  }
}

export function normalizeTeamsIdentity(value: string) {
  return normalize(value);
}
