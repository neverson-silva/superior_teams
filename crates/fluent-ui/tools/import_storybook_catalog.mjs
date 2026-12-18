#!/usr/bin/env node

import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const storybookUrl = "https://storybooks.fluentui.dev/react/index.json";
const fluentVersion = "9.75.3";
const fluentRevision = "24d5de1820cf21c3336cdea945c8142571ad95ba";
const outputRoot = resolve(process.argv[2] ?? fileURLToPath(new URL("../", import.meta.url)));
const response = await fetch(storybookUrl);
if (!response.ok) throw new Error(`Storybook index request failed: ${response.status}`);
const index = await response.json();

const componentTitles = new Set(
  Object.values(index.entries)
    .filter((entry) => entry.type === "docs" && entry.title.startsWith("Components/"))
    .map((entry) => entry.title),
);
const docs = Object.values(index.entries)
  .filter((entry) => entry.type === "docs" && componentTitles.has(entry.title))
  .sort((a, b) => a.title < b.title ? -1 : a.title > b.title ? 1 : 0);
const stories = Object.values(index.entries)
  .filter((entry) => entry.type === "story" && componentTitles.has(entry.title))
  .sort((a, b) => a.title < b.title ? -1 : a.title > b.title ? 1 : a.id < b.id ? -1 : 1);

const catalog = {
  metadata: {
    source: "Fluent UI React v9 Storybook",
    storybookIndex: storybookUrl,
    fluentPackageVersion: fluentVersion,
    fluentRepositoryRevision: fluentRevision,
    storybookIndexFormat: index.v,
    license: "MIT",
  },
  componentCount: docs.length,
  storyCount: stories.length,
  components: docs.map(({ id, title, importPath, tags }) => ({ id, title, importPath, tags })),
  stories: stories.map(({ id, title, name, importPath, componentPath, tags }) => ({
    id, title, name, importPath, componentPath, tags,
  })),
};
const text = `${JSON.stringify(catalog, null, 2)}\n`;
const dataPath = resolve(outputRoot, "data/storybook_catalog.json");
const rustPath = resolve(outputRoot, "src/generated/storybook_catalog.rs");
const kindsPath = resolve(outputRoot, "src/generated/component_kinds.rs");
await mkdir(dirname(dataPath), { recursive: true });
await mkdir(dirname(rustPath), { recursive: true });
await writeFile(dataPath, text);
await writeFile(
  `${dataPath}.sha256`,
  `${createHash("sha256").update(text).digest("hex")}  storybook_catalog.json\n`,
);
const rustRows = docs.map((doc) => {
  const names = stories.filter((story) => story.title === doc.title).map((story) => story.name);
  const storyList = names.map((name) => `        ${JSON.stringify(name)},`).join("\n");
  return `    StorybookComponent {\n        id: ${JSON.stringify(doc.id)},\n        title: ${JSON.stringify(doc.title)},\n        story_names: &[\n${storyList}\n        ],\n    },`;
}).join("\n");
const rust = `// Generated from the official Fluent UI React Storybook index. Do not edit by hand.\n\
pub struct StorybookComponent {\n\
    pub id: &'static str,\n\
    pub title: &'static str,\n\
    pub story_names: &'static [&'static str],\n\
}\n\
pub const STORYBOOK_COMPONENTS: &[StorybookComponent] = &[\n${rustRows}\n];\n\
pub const STORYBOOK_COMPONENT_COUNT: usize = ${docs.length};\n\
pub const STORYBOOK_STORY_COUNT: usize = ${stories.length};\n`;
await writeFile(rustPath, rust);
const toPascal = (value) => value.split(/[^A-Za-z0-9]+/).filter(Boolean)
  .map((part) => part[0].toUpperCase() + part.slice(1)).join("");
const kindFor = (doc) => {
  const pieces = doc.title.slice("Components/".length).split("/");
  return toPascal(pieces.at(-1));
};
const kinds = docs.map((doc) => ({ doc, kind: kindFor(doc) }));
if (new Set(kinds.map(({ kind }) => kind)).size !== kinds.length) {
  throw new Error("Storybook component names do not map to unique Rust variants");
}
const familyFor = (title) => {
  const group = title.slice("Components/".length).split("/")[0];
  if (["Button", "Link", "Toolbar"].includes(group)) return "Action";
  if (["Checkbox", "ColorPicker", "Combobox", "Dropdown", "Field", "InfoLabel", "Input", "Label", "RadioGroup", "Rating", "SearchBox", "Select", "Slider", "SpinButton", "SwatchPicker", "Switch", "TagPicker", "Textarea"].includes(group)) return "Input";
  if (["Accordion", "Breadcrumb", "Menu", "Nav", "Overflow", "TabList", "Tree"].includes(group)) return "Navigation";
  if (["Avatar", "AvatarGroup", "Badge", "DataGrid", "Image", "List", "Persona", "RatingDisplay", "Table", "Tag", "Text"].includes(group)) return "Data";
  if (["MessageBar", "ProgressBar", "Skeleton", "Spinner", "Toast"].includes(group)) return "Feedback";
  if (["Dialog", "Drawer", "Popover", "Portal", "TeachingPopover", "Tooltip"].includes(group)) return "Overlay";
  if (group === "FluentProvider") return "Provider";
  if (["Card", "Carousel", "Divider"].includes(group)) return "Layout";
  throw new Error(`Unmapped Storybook component family: ${title}`);
};
const kindLines = kinds.map(({ doc, kind }) => `    ${kind}, // ${doc.title}`).join("\n");
const allKinds = kinds.map(({ kind }) => `    ComponentKind::${kind},`).join("\n");
const titleMatch = kinds.map(({ doc, kind }) => `            Self::${kind} => ${JSON.stringify(doc.title)},`).join("\n");
const familyMatch = kinds.map(({ doc, kind }) => `            Self::${kind} => ComponentFamily::${familyFor(doc.title)},`).join("\n");
const kindsRust = `// Generated from the official Fluent UI React Storybook index. Do not edit by hand.\n\
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\n\
pub enum ComponentKind {\n${kindLines}\n}\n\
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\n\
pub enum ComponentFamily { Action, Input, Navigation, Data, Feedback, Overlay, Layout, Provider }\n\
impl ComponentKind {\n\
    pub const ALL: [Self; ${kinds.length}] = [\n${allKinds}\n    ];\n\
    pub const fn storybook_title(self) -> &'static str {\n\
        match self {\n${titleMatch}\n        }\n\
    }\n\
    pub const fn family(self) -> ComponentFamily {\n\
        match self {\n${familyMatch}\n        }\n\
    }\n\
}\n`;
await writeFile(kindsPath, kindsRust);
console.log(`Imported ${docs.length} component docs and ${stories.length} stories from Fluent UI v${fluentVersion}`);
