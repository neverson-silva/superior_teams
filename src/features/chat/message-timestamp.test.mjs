import assert from "node:assert/strict";
import test from "node:test";
import { createIntl } from "react-intl";
import { messages } from "../../i18n/messages.ts";
import { formatMessageTimestamp, localStartOfDay, messageTimestampProps } from "./message-timestamp.ts";

const locales = ["pt-BR", "es", "en-US", "fr"].map((locale) => {
  const intl = createIntl({ locale, messages: messages[locale] });
  return {
    locale,
    formatDate: intl.formatDate,
    formatTime: intl.formatTime,
    t: (id, values) => intl.formatMessage({ id }, values),
  };
});
const today = new Date(2026, 10, 29, 18, 10);
const sameTime = (day, year = 2026) => new Date(year, 10, day, 16, 41);

test("uses time, yesterday, weekday, short date or year as appropriate in each supported locale", () => {
  for (const formatter of locales) {
    const timestamp = (date) => formatMessageTimestamp(date, today, formatter);
    const hour = formatter.formatTime(sameTime(29), { hour: "2-digit", minute: "2-digit" });
    assert.equal(timestamp(sameTime(29)), hour);
    assert.ok(timestamp(sameTime(28)).includes(formatter.t("chat-screen.yesterday")));
    assert.ok(timestamp(sameTime(27)).includes(formatter.formatDate(sameTime(27), { weekday: "long" })));
    assert.ok(timestamp(sameTime(22)).includes(formatter.formatDate(sameTime(22), { month: "2-digit", day: "2-digit" })));
    assert.ok(timestamp(sameTime(27, 2025)).includes("2025"));
  }
  assert.equal(formatMessageTimestamp(sameTime(27), today, locales[0]), "sexta-feira 16:41");
});

test("crossing local midnight changes today's time to yesterday", () => {
  const sent = new Date(2026, 10, 28, 23, 59);
  const followingDay = new Date(2026, 10, 29);
  assert.equal(localStartOfDay(new Date(2026, 10, 29, 13)), +followingDay);
  assert.equal(formatMessageTimestamp(sent, sent, locales[0]), "23:59");
  assert.equal(formatMessageTimestamp(sent, followingDay, locales[0]), "Ontem 23:59");
});

test("timestamps expose full localized date details and skip invalid dates", () => {
  assert.equal(messageTimestampProps(today, locales[0]).dateTime, today.toISOString());
  assert.match(messageTimestampProps(today, locales[0]).title, /2026/);
  assert.equal(formatMessageTimestamp(new Date(NaN), today, locales[0]), "");
  assert.deepEqual(messageTimestampProps(new Date(NaN), locales[0]), {});
});
