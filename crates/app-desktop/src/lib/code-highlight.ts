import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import csharp from "highlight.js/lib/languages/csharp";
import css from "highlight.js/lib/languages/css";
import go from "highlight.js/lib/languages/go";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";

for (const [name, language] of Object.entries({ bash, csharp, css, go, java, javascript, json, python, rust, sql, typescript, xml })) {
  hljs.registerLanguage(name, language);
}
hljs.registerAliases(["html", "xml"], { languageName: "xml" });
hljs.registerAliases(["sh", "shell"], { languageName: "bash" });
hljs.registerAliases(["py"], { languageName: "python" });
hljs.registerAliases(["ts"], { languageName: "typescript" });
hljs.registerAliases(["js"], { languageName: "javascript" });
hljs.registerAliases(["cs"], { languageName: "csharp" });

const tokenClasses: Record<string, string> = {
  "hljs-keyword": "text-brand-bright font-medium",
  "hljs-built_in": "text-brand-bright",
  "hljs-type": "text-brand-bright",
  "hljs-title": "text-app-text font-semibold",
  "hljs-function": "text-app-text font-semibold",
  "hljs-string": "text-good",
  "hljs-number": "text-warning",
  "hljs-literal": "text-warning",
  "hljs-comment": "text-muted italic",
  "hljs-attr": "text-brand-bright",
  "hljs-attribute": "text-brand-bright",
  "hljs-variable": "text-app-text",
  "hljs-operator": "text-muted",
  "hljs-punctuation": "text-muted",
  "hljs-meta": "text-muted",
  "hljs-tag": "text-brand-bright",
  "hljs-name": "text-brand-bright",
  "hljs-selector-tag": "text-brand-bright",
  "hljs-selector-class": "text-brand-bright",
  "hljs-property": "text-warning",
};

export function highlightCode(code: string, language: string) {
  if (!hljs.getLanguage(language)) return escapeHtml(code);
  let html = hljs.highlight(code, { language, ignoreIllegals: true }).value;
  for (const [token, utility] of Object.entries(tokenClasses)) {
    html = html.replace(new RegExp(`class="${token}"`, "g"), `class="${utility}"`);
  }
  return html;
}

function escapeHtml(value: string) {
  return value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\"/g, "&quot;").replace(/'/g, "&#x27;");
}
