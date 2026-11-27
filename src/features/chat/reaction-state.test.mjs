import test from 'node:test';
import assert from 'node:assert/strict';
import { applyOwnReactionIntent, mergeReactionsInOrder, putReactionInOrder, reconcilePendingMessageReactions, restoreOwnReaction } from './reaction-state.ts';

const r = (reactionType, count = 1, isMine = false, ids = []) => ({ reactionType, count, isMine, people: ids.map((id) => ({ id, displayName: id, reactedAt: null })) });

test('existing reactions retain first-seen order as counts update and new reactions append', () => {
  let items = [r('❤️'), r('👍'), r('😂')];
  items = putReactionInOrder(items, r('👍', 2), '👍');
  items = putReactionInOrder(items, r('🎉'), '🎉');
  assert.deepEqual(items.map((item) => item.reactionType), ['❤️', '👍', '😂', '🎉']);
  assert.equal(items[1].count, 2);
});

test('incoming refetch preserves known order and a pending local group', () => {
  const merged = mergeReactionsInOrder([r('❤️'), r('👍', 2, true, ['me', 'other']), r('😂')], [r('😂', 2), r('🎉'), r('❤️', 3), r('👍')], new Set(['👍']));
  assert.deepEqual(merged.map((item) => item.reactionType), ['❤️', '👍', '😂', '🎉']);
  assert.equal(merged[1].count, 2);
  assert.equal(merged[2].count, 2);
});

test('optimistic add is immediate, toggles count, and an existing type does not move', () => {
  const original = [r('❤️'), r('👍', 1, false, ['other']), r('😂')];
  const next = applyOwnReactionIntent(original, '👍', true, { id: 'me', displayName: 'Me' });
  assert.deepEqual(next.map((item) => item.reactionType), ['❤️', '👍', '😂']);
  assert.equal(next[1].count, 2);
  assert.equal(next[1].isMine, true);
});

test('rollback reverts only the local contribution and preserves another participant', () => {
  const before = [r('❤️'), r('👍', 1, false, ['other']), r('😂')];
  const optimistic = applyOwnReactionIntent(before, '👍', true, { id: 'me', displayName: 'Me' });
  const rolledBack = restoreOwnReaction(optimistic, '👍', null, { id: 'me', displayName: 'Me' });
  assert.deepEqual(rolledBack.map((item) => item.reactionType), ['❤️', '👍', '😂']);
  assert.equal(rolledBack[1].count, 1);
  assert.equal(rolledBack[1].people[0].id, 'other');
  assert.equal(rolledBack[1].isMine, false);
});

test('removal of last participant deletes the group; reinsertion appends it', () => {
  let items = [r('❤️'), r('👍', 1, true, ['me']), r('😂')];
  items = applyOwnReactionIntent(items, '👍', false, { id: 'me', displayName: 'Me' });
  assert.deepEqual(items.map((item) => item.reactionType), ['❤️', '😂']);
  items = applyOwnReactionIntent(items, '👍', true, { id: 'me', displayName: 'Me' });
  assert.deepEqual(items.map((item) => item.reactionType), ['❤️', '😂', '👍']);
});

test('bounded local hydration keeps pending reaction intents and refreshes other groups', () => {
  const current = { id: 'm1', chatId: 'c1', reactions: [r('❤️'), r('👍', 2, true, ['me', 'other']), r('😂')] };
  const localPage = { ...current, reactions: [r('🎉'), r('😂', 3)] };
  const pending = new Set(['c1\u001fm1\u001f👍']);
  const [hydrated] = reconcilePendingMessageReactions([localPage], new Map([['m1', current]]), pending);
  assert.deepEqual(hydrated.reactions.map((item) => item.reactionType), ['👍', '😂', '🎉']);
  assert.equal(hydrated.reactions[0].count, 2);
  assert.equal(hydrated.reactions[1].count, 3);
});
