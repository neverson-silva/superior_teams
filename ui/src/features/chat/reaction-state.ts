import { useLocaleStore } from "../../i18n/locale";
import { dayjs } from "../../lib/date-time.ts";

export type ReactionPerson = { id: string; displayName: string | null; reactedAt: string | null };
export type ReactionSummary = {
  reactionType: string;
  count: number;
  isMine: boolean;
  customContentId?: string | null;
  displayName?: string | null;
  people: ReactionPerson[];
};

function currentUserDisplayName() {
  const locale = useLocaleStore.getState().locale;
  return ({ "pt-BR": "Você", es: "Tú", "en-US": "You", fr: "Vous" } as const)[locale];
}

/** Replace/update one reaction without changing the position of an existing group. */
export function putReactionInOrder<T extends { reactionType: string }>(items: T[], next: T | null, type: string): T[] {
  const index = items.findIndex((item) => item.reactionType === type);
  if (!next) return index < 0 ? items : items.filter((item) => item.reactionType !== type);
  if (index < 0) return [...items, next];
  const result = [...items];
  result[index] = next;
  return result;
}

/** Keep the first-seen order, merge current server values, and retain in-flight local intentions. */
export function mergeReactionsInOrder<T extends ReactionSummary>(
  current: T[], incoming: T[], pendingTypes: ReadonlySet<string> = new Set(),
): T[] {
  const incomingByType = new Map(incoming.map((reaction) => [reaction.reactionType, reaction]));
  const result: T[] = [];
  for (const old of current) {
    const remote = incomingByType.get(old.reactionType);
    if (pendingTypes.has(old.reactionType)) result.push(old);
    else if (remote) { result.push(remote); incomingByType.delete(old.reactionType); }
  }
  for (const remote of incoming) {
    if (!incomingByType.has(remote.reactionType) || pendingTypes.has(remote.reactionType)) continue;
    result.push(remote);
    incomingByType.delete(remote.reactionType);
  }
  for (const old of current) {
    if (pendingTypes.has(old.reactionType) && !result.some((item) => item.reactionType === old.reactionType)) result.push(old);
  }
  return result;
}

/** Preserve an in-flight local reaction while a bounded SQLite hydration replaces a message record. */
export function reconcilePendingMessageReactions<T extends { id: string; chatId: string; reactions: ReactionSummary[] }>(
  incoming: T[], currentRecords: ReadonlyMap<string, T>, pendingKeys: ReadonlySet<string>,
): T[] {
  return incoming.map((message) => {
    const current = currentRecords.get(message.id);
    if (!current || current.chatId !== message.chatId) return message;
    const prefix = `${message.chatId}\u001f${message.id}\u001f`;
    const pendingTypes = new Set([...pendingKeys]
      .filter((key) => key.startsWith(prefix))
      .map((key) => key.slice(prefix.length)));
    if (pendingTypes.size === 0) return message;
    return { ...message, reactions: mergeReactionsInOrder(current.reactions, message.reactions, pendingTypes) };
  });
}

export function applyOwnReactionIntent(
  reactions: ReactionSummary[], reactionType: string, mine: boolean,
  user: { id: string; displayName: string | null } | null,
): ReactionSummary[] {
  const existing = reactions.find((reaction) => reaction.reactionType === reactionType);
  if (Boolean(existing?.isMine) === mine) return reactions;
  const userId = user?.id || "current-user";
  const people = existing?.people ?? [];
  const nextPeople = mine
    ? [...people.filter((person) => person.id !== userId), { id: userId, displayName: user?.displayName ?? currentUserDisplayName(), reactedAt: dayjs.utc().toISOString() }]
    : people.filter((person) => person.id !== userId);
  const next = mine
    ? { ...existing, reactionType, count: (existing?.count ?? 0) + 1, isMine: true, people: nextPeople }
    : existing && existing.count > 1
      ? { ...existing, count: existing.count - 1, isMine: false, people: nextPeople }
      : null;
  return putReactionInOrder(reactions, next, reactionType);
}

/** Roll back only this account's contribution, preserving remote participants and their order. */
export function restoreOwnReaction(
  reactions: ReactionSummary[], reactionType: string, previous: ReactionSummary | null,
  user: { id: string; displayName: string | null } | null,
): ReactionSummary[] {
  const current = reactions.find((reaction) => reaction.reactionType === reactionType) ?? null;
  const wasMine = Boolean(previous?.isMine);
  const isMine = Boolean(current?.isMine);
  if (wasMine === isMine) return reactions;
  const userId = user?.id || "current-user";
  if (wasMine && previous) {
    const people = current?.people ?? previous.people;
    const restoredPeople = people.some((person) => person.id === userId)
      ? people
      : [...people, previous.people.find((person) => person.id === userId) ?? { id: userId, displayName: user?.displayName ?? currentUserDisplayName(), reactedAt: null }];
    return putReactionInOrder(reactions, {
      ...(current ?? previous), reactionType, count: (current?.count ?? 0) + 1, isMine: true, people: restoredPeople,
    }, reactionType);
  }
  if (!current) return reactions;
  const people = current.people.filter((person) => person.id !== userId);
  return putReactionInOrder(reactions, current.count > 1
    ? { ...current, count: current.count - 1, isMine: false, people }
    : null, reactionType);
}
