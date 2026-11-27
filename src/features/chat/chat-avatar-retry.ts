const retryDelaysMs = [1_500, 5_000, 15_000] as const;

export function customAvatarRetryDelay(attempt: number): number | null {
  return retryDelaysMs[attempt] ?? null;
}
