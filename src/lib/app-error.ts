export type AppIssue = { code?: string; message: string };

const ERROR_CODE = /^[a-z][a-z0-9_]*$/;

function readMessage(message: string, fallbackMessage: string): AppIssue {
  const normalized = message.trim();
  if (!normalized) return { message: fallbackMessage };

  try {
    const parsed: unknown = JSON.parse(normalized);
    if (parsed && typeof parsed === "object" && "message" in parsed) {
      const value = parsed as { code?: unknown; message?: unknown };
      if (typeof value.message === "string") {
        return {
          code: typeof value.code === "string" ? value.code : undefined,
          message: value.message,
        };
      }
    }
  } catch { /* Tauri may return a plain message or `code: message`. */ }

  const separator = normalized.indexOf(": ");
  if (separator > 0) {
    const code = normalized.slice(0, separator);
    if (ERROR_CODE.test(code)) return { code, message: normalized.slice(separator + 2) };
  }

  return { message: normalized };
}

export function readAppError(
  error: unknown,
  fallbackMessage = "Ocorreu um erro ao acessar o aplicativo.",
): AppIssue {
  if (error && typeof error === "object") {
    const value = error as { code?: unknown; message?: unknown };
    if (typeof value.message === "string") {
      if (typeof value.code !== "string") return readMessage(value.message, fallbackMessage);
      return {
        code: value.code,
        message: value.message,
      };
    }
  }

  if (typeof error !== "string") return { message: fallbackMessage };
  return readMessage(error, fallbackMessage);
}
