import { createIntl } from "react-intl";
import type { ConfigType } from "dayjs";
import { dateForFormatting, getAccountTimeZone } from "../lib/date-time";
import { messages, type MessageId } from "./messages";
import { localeTag, useLocaleStore, type AppLocale } from "./locale";

const FORMATTER_CACHE_LIMIT = 48;
const dateTimeFormatters = new Map<string, Intl.DateTimeFormat>();
const numberFormatters = new Map<string, Intl.NumberFormat>();
const collators = new Map<string, Intl.Collator>();
const intlFormatters = new Map<AppLocale, ReturnType<typeof createIntl>>();

export type MessageValues = Record<string, string | number | Date | boolean | null | undefined>;

function intlFor(locale: AppLocale) {
  let intl = intlFormatters.get(locale);
  if (!intl) {
    intl = createIntl({ locale: localeTag(locale), defaultLocale: "pt-BR", messages: messages[locale] });
    intlFormatters.set(locale, intl);
  }
  return intl;
}

/** FormatJS adapter for startup, native callbacks, and other code outside React. */
export function formatMessage(id: MessageId, values?: MessageValues): string;
export function formatMessage(locale: AppLocale, id: MessageId, values?: MessageValues): string;
export function formatMessage(
  localeOrId: AppLocale | MessageId,
  idOrValues?: MessageId | MessageValues,
  legacyValues?: MessageValues,
) {
  const isLegacyCall = (localeOrId === "pt-BR" || localeOrId === "es" || localeOrId === "en-US" || localeOrId === "fr")
    && (idOrValues === undefined || typeof idOrValues === "string");
  const locale = isLegacyCall ? localeOrId as AppLocale : useLocaleStore.getState().locale;
  const id = isLegacyCall ? idOrValues as MessageId : localeOrId as MessageId;
  const values = isLegacyCall ? legacyValues : idOrValues as MessageValues | undefined;
  return intlFor(locale).formatMessage({ id }, values);
}

function cachedFormatter<T>(cache: Map<string, T>, key: string, create: () => T): T {
  const existing = cache.get(key);
  if (existing) return existing;
  const formatter = create();
  if (cache.size >= FORMATTER_CACHE_LIMIT) cache.delete(cache.keys().next().value!);
  cache.set(key, formatter);
  return formatter;
}

function optionsKey(options: object | undefined) {
  return JSON.stringify(Object.entries(options ?? {}).sort(([left], [right]) => left.localeCompare(right)));
}

export function dateTimeFormat(options?: Intl.DateTimeFormatOptions, locale: AppLocale = useLocaleStore.getState().locale) {
  const tag = localeTag(locale);
  const resolvedOptions = { ...options, timeZone: options?.timeZone ?? getAccountTimeZone() };
  return cachedFormatter(dateTimeFormatters, `${tag}:${optionsKey(resolvedOptions)}`, () => new Intl.DateTimeFormat(tag, resolvedOptions));
}

export function formatDate(value: ConfigType, options?: Intl.DateTimeFormatOptions, locale?: AppLocale) {
  const timeZone = options?.timeZone ?? getAccountTimeZone();
  const date = dateForFormatting(value, timeZone);
  return date.isValid() ? dateTimeFormat({ ...options, timeZone }, locale).format(date.valueOf()) : "";
}

export function formatNumber(value: number, options?: Intl.NumberFormatOptions, locale: AppLocale = useLocaleStore.getState().locale) {
  const tag = localeTag(locale);
  return cachedFormatter(numberFormatters, `${tag}:${optionsKey(options)}`, () => new Intl.NumberFormat(tag, options)).format(value);
}

export function compareLocaleText(left: string, right: string, locale: AppLocale = useLocaleStore.getState().locale) {
  const tag = localeTag(locale);
  return cachedFormatter(collators, `${tag}:base`, () => new Intl.Collator(tag, { sensitivity: "base", numeric: true })).compare(left, right);
}

export function formatFileSize(bytes: number, locale: AppLocale = useLocaleStore.getState().locale) {
  const safeBytes = Math.max(0, bytes);
  const units = [
    { value: 1024 ** 3, unit: "gigabyte" },
    { value: 1024 ** 2, unit: "megabyte" },
    { value: 1024, unit: "kilobyte" },
    { value: 1, unit: "byte" },
  ] as const;
  const selected = units.find(({ value }) => safeBytes >= value) ?? { value: 1, unit: "byte" as const };
  const amount = safeBytes / selected.value;
  const maximumFractionDigits = selected.unit === "byte" || amount >= 10 ? 0 : 1;
  const tag = localeTag(locale);
  const key = `${tag}:unit:${selected.unit}:${maximumFractionDigits}`;
  return cachedFormatter(numberFormatters, key, () => new Intl.NumberFormat(tag, {
    style: "unit",
    unit: selected.unit,
    unitDisplay: "short",
    maximumFractionDigits,
  })).format(amount);
}
