import { formatAppError } from "../i18n/error-catalog";
import { useLocaleStore } from "../i18n/locale";

export type AppIssue = { code?: string; message: string; detail?: string };

const ERROR_CODE = /^[a-z][a-z0-9_]*$/;

function currentLocale() {
  return useLocaleStore.getState().locale;
}

function localizedIssue(code: string | undefined, detail: string | undefined, fallbackMessage: string): AppIssue {
  const locale = currentLocale();
  const message = code ? formatAppError(code, locale) : fallbackMessage;
  return { code, message, ...(detail ? { detail } : {}) };
}

function parseErrorMessage(message: string, fallbackMessage: string): AppIssue {
  const normalized = message.trim();
  if (!normalized) return localizedIssue(undefined, undefined, fallbackMessage);

  try {
    const parsed: unknown = JSON.parse(normalized);
    if (parsed && typeof parsed === "object" && "message" in parsed) {
      const value = parsed as { code?: unknown; message?: unknown; detail?: unknown };
      const code = typeof value.code === "string" ? value.code : undefined;
      const detail = typeof value.detail === "string" ? value.detail : typeof value.message === "string" ? value.message : undefined;
      return localizedIssue(code, detail, fallbackMessage);
    }
  } catch { /* Tauri may return a plain message or `code: message`. */ }

  const separator = normalized.indexOf(": ");
  if (separator > 0) {
    const code = normalized.slice(0, separator);
    if (ERROR_CODE.test(code)) return localizedIssue(code, normalized.slice(separator + 2), fallbackMessage);
  }

  return { message: fallbackMessage, detail: normalized };
}

/** Keeps backend/API details available for diagnostics while returning localized UI copy. */
export function readAppError(
  error: unknown,
  fallbackMessage = formatAppError(undefined, currentLocale()),
): AppIssue {
  if (error && typeof error === "object") {
    const value = error as { code?: unknown; message?: unknown; detail?: unknown };
    if (typeof value.message === "string") {
      const code = typeof value.code === "string" ? value.code : undefined;
      const detail = typeof value.detail === "string" ? value.detail : value.message;
      return localizedIssue(code, detail, fallbackMessage);
    }
  }
  if (typeof error !== "string") return localizedIssue(undefined, undefined, fallbackMessage);
  return parseErrorMessage(error, fallbackMessage);
}
