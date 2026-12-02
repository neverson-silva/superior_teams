import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const stylesheetPath = resolve(root, "src/styles.css");
const outputPath = resolve(root, "docs/design-system/superiorteams-dark-source-inventory.json");
const stylesheet = await readFile(stylesheetPath, "utf8");

function blockFor(selector) {
  const start = stylesheet.indexOf(selector);
  if (start < 0) throw new Error(`CSS block not found: ${selector}`);
  const open = stylesheet.indexOf("{", start);
  let depth = 0;
  for (let cursor = open; cursor < stylesheet.length; cursor += 1) {
    if (stylesheet[cursor] === "{") depth += 1;
    if (stylesheet[cursor] === "}") {
      depth -= 1;
      if (depth === 0) return stylesheet.slice(open + 1, cursor);
    }
  }
  throw new Error(`Unclosed CSS block: ${selector}`);
}

function declarations(block) {
  return Object.fromEntries(
    [...block.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)]
      .map(([, name, value]) => [name, value.trim()]),
  );
}

const theme = declarations(blockFor("@theme inline"));
const dark = declarations(blockFor(':root,\n:root[data-theme="dark"]'));
const light = declarations(blockFor(':root[data-theme="light"]'));
const variableNames = [...new Set([...Object.keys(dark), ...Object.keys(light)])].sort();

const inventory = {
  schemaVersion: 1,
  generatedAt: new Date().toISOString(),
  scope: "SuperiorTeams source declarations; not runtime-computed styles and not a Microsoft Teams reference inventory.",
  source: "src/styles.css",
  referenceMeasurementStatus: "tracked separately; partial runtime evidence is recorded outside this source inventory",
  referenceEvidence: "docs/design-system/teams-dark-mode-runtime-evidence.json",
  tokenCount: { dark: Object.keys(dark).length, light: Object.keys(light).length, theme: Object.keys(theme).length },
  themes: Object.fromEntries(variableNames.map((name) => [name, {
    dark: dark[name] ?? null,
    light: light[name] ?? null,
    tailwind: theme[name] ?? null,
    reference: null,
  }])),
  typographyDeclarations: Object.fromEntries(Object.entries(theme).filter(([name]) =>
    name.startsWith("--font-") || name.startsWith("--text-") || name.startsWith("--tracking-"),
  )),
  dimensionDeclarations: Object.fromEntries(Object.entries(theme).filter(([name]) =>
    name.startsWith("--spacing-") || name.startsWith("--radius-") || name.startsWith("--size-"),
  )),
  limitations: [
    "CSS declarations do not establish which font files or fallbacks the WebView actually rendered.",
    "This inventory does not measure computed styles, pseudo-elements, SVG geometry, element bounds, zoom, device scale, or interaction states.",
    "Reference values remain null in this source-only inventory; sampled Teams runtime values are recorded in the linked evidence file.",
  ],
};

await mkdir(dirname(outputPath), { recursive: true });
await writeFile(outputPath, `${JSON.stringify(inventory, null, 2)}\n`);
console.log(`Wrote ${outputPath.replace(`${root}/`, "")} (${variableNames.length} theme variables).`);
