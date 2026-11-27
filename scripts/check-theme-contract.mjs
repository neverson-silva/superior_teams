import { readFileSync, readdirSync } from "node:fs";
import { extname, join } from "node:path";

const root = process.cwd();
const stylesheet = readFileSync(join(root, "src/styles.css"), "utf8");
const design = readFileSync(join(root, "DESIGN.MD"), "utf8");
const entry = readFileSync(join(root, "src/main.tsx"), "utf8");
const provider = readFileSync(join(root, "src/components/ThemeProvider.tsx"), "utf8");
const appStore = readFileSync(join(root, "src/stores/app.store.ts"), "utf8");
const viteConfig = readFileSync(join(root, "vite.config.ts"), "utf8");
const failures = [];
const colorLiteral = /#[\da-f]{3,8}\b|\b(?:rgb|rgba|hsl|hsla)\(/i;
const colorProperty = /(?:^|[;{]\s*)(?:color|background(?:-color)?|border(?:-[a-z]+)?-color|outline-color|fill|stroke|box-shadow|text-shadow)\s*:\s*([^;{}]+)/gim;
const cssColorNames = new Set(`aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen`.split(/\s+/));

function walk(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((item) => {
    const path = join(directory, item.name);
    return item.isDirectory() ? walk(path) : [path];
  });
}

const darkStart = stylesheet.indexOf(":root,\n:root[data-theme=\"dark\"]");
const lightStart = stylesheet.indexOf(':root[data-theme="light"]');
function blockEnd(source, start) {
  const open = source.indexOf("{", start);
  if (open < 0) return -1;
  let depth = 0;
  for (let index = open; index < source.length; index += 1) {
    if (source[index] === "{") depth += 1;
    if (source[index] === "}" && --depth === 0) return index + 1;
  }
  return -1;
}

if (darkStart < 0 || lightStart < 0 || lightStart <= darkStart) {
  failures.push("src/styles.css precisa definir os mapas dark e light em blocos próprios.");
} else {
  const darkEnd = blockEnd(stylesheet, darkStart);
  const lightEnd = blockEnd(stylesheet, lightStart);
  if (darkEnd < 0 || lightEnd < 0 || darkEnd > lightStart) {
    failures.push("Os mapas de cores dark e light precisam ter blocos CSS válidos e separados.");
  }
  const dark = stylesheet.slice(darkStart, darkEnd);
  const light = stylesheet.slice(lightStart, lightEnd);
  const tokenNames = (block) => new Set([...block.matchAll(/^\s*(--[\w-]+)\s*:/gm)].map((match) => match[1]));
  const darkTokens = tokenNames(dark);
  const lightTokens = tokenNames(light);
  for (const name of darkTokens) if (!lightTokens.has(name)) failures.push(`Token ${name} não tem valor light.`);
  for (const name of lightTokens) if (!darkTokens.has(name)) failures.push(`Token ${name} não tem valor dark.`);

  const theme = stylesheet.slice(0, darkStart);
  const aliases = new Set([...theme.matchAll(/--color-[\w-]+:\s*var\((--[\w-]+)\)/g)].map((match) => match[1]));
  const inventoryStart = design.indexOf("### Complete Tailwind color-token inventory");
  const inventory = inventoryStart >= 0 ? design.slice(inventoryStart) : "";
  const inventoryLine = inventory.split(/\r?\n/).find((line) => line.startsWith("`") && line.includes(" · ")) ?? "";
  const inventoryList = inventoryLine ? inventoryLine.slice(1, -1).split(" · ") : [];
  const inventoryNames = new Set(inventoryList);
  const documentedCount = Number(design.match(/\*\*(\d+) named color roles\*\*/)?.[1] ?? NaN);
  if (inventoryStart < 0) failures.push("DESIGN.MD precisa manter o inventário completo de tokens semânticos.");
  if (inventoryNames.size !== inventoryList.length) failures.push("DESIGN.MD contém nomes duplicados no inventário de cores semânticas.");
  if (!Number.isFinite(documentedCount) || documentedCount !== inventoryNames.size) {
    failures.push(`A contagem do inventário no DESIGN.MD precisa corresponder aos ${inventoryNames.size} tokens listados.`);
  }
  for (const name of darkTokens) {
    if (!aliases.has(name) && !["--panel-shadow"].includes(name)) {
      failures.push(`Token semântico ${name} não está exposto como utilitário Tailwind em @theme.`);
    }
    const utilityName = name.replace(/^--/, "");
    if (name !== "--panel-shadow" && !inventoryNames.has(utilityName)) {
      failures.push(`Token ${utilityName} está ausente do inventário de cores em DESIGN.MD.`);
    }
  }

  // Color literals belong only to the two named palettes. In particular, a CSS
  // custom property declared inside a component selector is not a theme token.
  const stylesheetWithoutPalettes = stylesheet.slice(0, darkStart)
    + stylesheet.slice(darkEnd, lightStart)
    + stylesheet.slice(lightEnd);
  if (colorLiteral.test(stylesheetWithoutPalettes)) {
    failures.push("src/styles.css contém cor literal fora dos mapas semânticos dark/light.");
  }
  const componentStyles = stylesheet.slice(lightEnd);
  for (const match of componentStyles.matchAll(colorProperty)) {
    const value = match[1];
    if (/\b(?:#[\da-f]{3,8}|(?:rgb|rgba|hsl|hsla)\s*\(|transparent\s*\()/i.test(value)) {
      failures.push(`src/styles.css usa valor de cor direto fora dos mapas: ${value.trim()}.`);
      continue;
    }
    const valueWithoutTokens = value.replace(/var\([^)]*\)/g, "");
    const namedColor = [...cssColorNames].find((name) => new RegExp(`\\b${name}\\b`, "i").test(valueWithoutTokens));
    if (namedColor) failures.push(`src/styles.css usa a cor CSS direta "${namedColor}" fora dos mapas semânticos.`);
  }
}

for (const file of walk(join(root, "src"))) {
  if (![".css", ".ts", ".tsx"].includes(extname(file))) continue;
  const lines = readFileSync(file, "utf8").split(/\r?\n/);
  lines.forEach((line, index) => {
    if (!file.endsWith("styles.css") && colorLiteral.test(line)) {
      failures.push(`${file.slice(root.length + 1)}:${index + 1} contém cor direta fora do registro de tokens.`);
    }
    if (/\b(?:bg|text|border|ring|outline|fill|stroke)-(?:black|white|slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)(?:-\d{2,3})?(?:\b|\/)/.test(line)) {
      failures.push(`${file.slice(root.length + 1)}:${index + 1} usa cor direta do Tailwind em vez de um token semântico.`);
    }
    if (/\b(?:bg|text|border|ring|outline|fill|stroke)-\[(?:#[\da-f]{3,8}|(?:rgb|rgba|hsl|hsla)\s*\(|(?:black|white|red|blue|green|gray|grey|purple|orange|yellow|pink|transparent)\s*\])/i.test(line)) {
      failures.push(`${file.slice(root.length + 1)}:${index + 1} usa cor arbitrária no Tailwind em vez de um token semântico.`);
    }
  });
  if (!file.endsWith("styles.css")) {
    const source = readFileSync(file, "utf8");
    for (const match of source.matchAll(/style=\{\{([\s\S]*?)\}\}/g)) {
      if (/\b(?:color|backgroundColor|borderColor|fill|stroke)\s*:\s*["'](?:#[\da-f]{3,8}|(?:rgb|rgba|hsl|hsla)\s*\(|black|white|red|blue|green|gray|grey|purple|orange|yellow|pink)[^"']*["']/i.test(match[1])) {
        failures.push(`${file.slice(root.length + 1)} contém cor inline direta em vez de usar um token semântico.`);
      }
    }
  }
}

if (!entry.includes("<ThemeProvider>") || !provider.includes("root.dataset.theme = theme") || !provider.includes("root.style.colorScheme = theme")) {
  failures.push("ThemeProvider precisa envolver a raiz e aplicar data-theme e color-scheme.");
}
if (!stylesheet.startsWith('@import "tailwindcss";') || !stylesheet.includes("@theme inline")) {
  failures.push("Tailwind CSS 4 precisa ser importado e receber os tokens semânticos por @theme inline.");
}
if (!viteConfig.includes("tailwindcss()")) failures.push("O plugin oficial Tailwind CSS 4 precisa estar ativo no Vite.");
if (!provider.includes('const AVAILABLE_THEMES: readonly ThemePreference[] = ["dark", "light"]')) {
  failures.push("ThemeProvider precisa declarar dark e light como temas disponíveis, mesmo sem expor um seletor na interface.");
}
if (!provider.includes("export function useTheme()") || !provider.includes("setTheme")) {
  failures.push("ThemeProvider precisa expor o tema e sua atualização pelo contexto da aplicação.");
}
if (!provider.includes("useAppStore.persist.rehydrate()") || !provider.includes("useAppStore.persist.hasHydrated()")) {
  failures.push("ThemeProvider precisa hidratar a preferência persistida do Zustand antes de renderizar a interface.");
}
if (!appStore.includes('themePreference: "dark"')) failures.push("O tema padrão de primeira execução deve ser dark.");
if (!appStore.includes('name: "superior-teams.app-settings"') || !appStore.includes("createTauriJSONStorage()")) {
  failures.push("A preferência de tema precisa persistir no storage Tauri compartilhado pelo Zustand.");
}
if (!readFileSync(join(root, "index.html"), "utf8").includes('data-theme="dark"')) {
  failures.push("index.html precisa iniciar no tema dark antes da hidratação do Zustand.");
}

if (!appStore.includes('=== "light" ? "light" : "dark"')) {
  failures.push("Zustand precisa usar dark como padrão e restaurar apenas preferências dark/light válidas.");
}

if (failures.length) {
  console.error(failures.map((failure) => `- ${failure}`).join("\n"));
  process.exitCode = 1;
} else {
  console.log("Theme contract OK: tokens Tailwind mapeados para dark/light, sem cores avulsas e ThemeProvider ativo.");
}
