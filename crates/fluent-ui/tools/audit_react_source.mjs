#!/usr/bin/env node

// Build a reproducible inventory of the pinned Fluent UI React implementation
// checked out for a source audit. This is a development tool; the crate does
// not depend on Node, React, or the audit checkout.

import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const crate = path.resolve(here, '..');
const sourceRoot = path.resolve(process.argv[2] ?? '');
const catalogPath = path.join(crate, 'data/storybook_catalog.json');
const catalog = JSON.parse(fs.readFileSync(catalogPath, 'utf8'));
const sha = catalog.metadata.fluentRepositoryRevision;

if (!sourceRoot || !fs.existsSync(path.join(sourceRoot, 'packages/react-components'))) {
  console.error('usage: node tools/audit_react_source.mjs /path/to/fluentui-checkout');
  process.exit(2);
}

const reactComponentsRoot = path.join(sourceRoot, 'packages/react-components');
const reactComponentsIndex = path.join(reactComponentsRoot, 'react-components/src/index.ts');
if (!fs.existsSync(reactComponentsIndex)) {
  console.error('The checkout does not contain packages/react-components/react-components/src/index.ts');
  process.exit(2);
}
const checkedOutSha = execFileSync('git', ['-C', sourceRoot, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
if (checkedOutSha !== sha) {
  throw new Error(`Expected Fluent UI commit ${sha}, found ${checkedOutSha}`);
}

function listFiles(directory) {
  if (!fs.existsSync(directory)) return [];
  const result = [];
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const file = path.join(directory, entry.name);
    if (entry.isDirectory()) result.push(...listFiles(file));
    else result.push(file);
  }
  return result;
}

function markdownCell(value) {
  return String(value).replaceAll('|', '\\|').replaceAll('\n', ' ');
}

function publicComponentInventory() {
  const indexSource = fs.readFileSync(reactComponentsIndex, 'utf8');
  const blocks = indexSource.matchAll(/export\s+(type\s+)?\{([\s\S]*?)\}\s+from\s+['"](@fluentui\/react-[^'"]+)['"]/g);
  const components = [];
  for (const match of blocks) {
    if (match[1]) continue;
    const packageName = match[3].slice('@fluentui/'.length);
    const packageRoot = path.join(reactComponentsRoot, packageName);
    const body = match[2].replace(/\/\/[^\n]*/g, '');
    for (const entry of body.split(',')) {
      const symbols = entry.trim().split(/\s+as\s+/);
      const sourceName = symbols[0]?.trim();
      const exportName = symbols[1]?.trim() || sourceName;
      if (!sourceName || !exportName) continue;
      const componentDirectory = path.join(packageRoot, 'library/src/components', sourceName);
      const implementation = path.join(componentDirectory, `${sourceName}.tsx`);
      if (!fs.existsSync(implementation)) continue;
      const types = path.join(componentDirectory, `${sourceName}.types.ts`);
      const tests = listFiles(componentDirectory)
        .filter(file => /\.test\.tsx?$/.test(file))
        .map(file => path.relative(sourceRoot, file).split(path.sep).join('/'))
        .sort();
      components.push({
        name: exportName,
        sourceName,
        package: `@fluentui/${packageName}`,
        source: path.relative(sourceRoot, implementation).split(path.sep).join('/'),
        types: fs.existsSync(types)
          ? path.relative(sourceRoot, types).split(path.sep).join('/')
          : null,
        tests,
      });
    }
  }
  components.sort((a, b) => {
    const packageOrder = a.package < b.package ? -1 : a.package > b.package ? 1 : 0;
    return packageOrder || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
  });
  const packageJson = path.join(reactComponentsRoot, 'react-components/package.json');
  const umbrella = JSON.parse(fs.readFileSync(packageJson, 'utf8'));
  const exportNames = components.map(component => component.name);
  if (components.length === 0 || new Set(exportNames).size !== components.length) {
    throw new Error(`The pinned source has an empty or duplicate public API inventory (${components.length} entries)`);
  }
  return {
    repository: 'microsoft/fluentui',
    commit: sha,
    license: 'MIT',
    umbrellaPackage: '@fluentui/react-components',
    umbrellaVersion: umbrella.version,
    exportSource: 'packages/react-components/react-components/src/index.ts',
    componentCount: components.length,
    components,
  };
}

const apiInventory = publicComponentInventory();
const apiInventoryText = `${JSON.stringify(apiInventory, null, 2)}\n`;
fs.writeFileSync(
  path.join(crate, 'data/react_component_api_catalog.json'),
  apiInventoryText,
);
fs.writeFileSync(
  path.join(crate, 'data/react_component_api_catalog.json.sha256'),
  `${createHash('sha256').update(apiInventoryText).digest('hex')}  react_component_api_catalog.json\n`,
);
const componentNames = apiInventory.components.map(component => component.name);
const apiContract = [
  '// Generated from data/react_component_api_catalog.json by tools/audit_react_source.mjs.',
  '// This compile-time import keeps every upstream component name on the public Rust surface.',
  '#[cfg(test)]',
  'mod tests {',
  '    #[allow(unused_imports)]',
  `    use crate::components::{${componentNames.join(', ')}};`,
  '',
  '    #[test]',
  '    fn all_pinned_react_component_exports_have_rust_api_names() {',
  '        let exports = [',
  ...componentNames.map(name => `            stringify!(${name}),`),
  '        ];',
  `        assert_eq!(exports.len(), ${apiInventory.componentCount});`,
  '        assert_eq!(exports[0], "Accordion");',
  '        assert_eq!(exports[exports.len() - 1], "TreeItemPersonaLayout");',
  '    }',
  '}',
  '',
].join('\n');
fs.writeFileSync(path.join(crate, 'src/public_api_contract.rs'), apiContract);

const rows = catalog.components.map(component => {
  const match = component.importPath.match(/packages\/react-components\/([^/]+)\//);
  const packageName = match?.[1] ?? 'unmapped';
  const packageRoot = path.join(sourceRoot, 'packages/react-components', packageName);
  const sourceFiles = listFiles(path.join(packageRoot, 'library/src/components'))
    .filter(file => /\.tsx?$/.test(file));
  const tests = listFiles(packageRoot).filter(file =>
    /(?:__tests__|\.spec\.|\.test\.)/.test(file) && /\.(?:tsx?|ts)$/.test(file),
  );
  const specFile = ['Spec.md', 'SPEC.md'].map(file => path.join(packageRoot, 'library/docs', file))
    .find(fs.existsSync);
  const spec = specFile ? path.relative(sourceRoot, specFile) : 'No package spec';
  const packageJson = path.join(packageRoot, 'library/package.json');
  const pkg = fs.existsSync(packageJson) ? JSON.parse(fs.readFileSync(packageJson, 'utf8')) : {};
  const componentDirectory = path.join(packageRoot, 'library/src/components');
  const directComponents = fs.existsSync(componentDirectory)
    ? fs.readdirSync(componentDirectory, { withFileTypes: true })
      .filter(entry => entry.isDirectory())
      .map(entry => entry.name)
    : [];
  return {
    title: component.title.replace(/^Components\//, ''),
    packageName,
    version: pkg.version ?? 'unknown',
    spec,
    sourceFileCount: sourceFiles.length,
    testFileCount: tests.length,
    modules: directComponents.join(', '),
  };
});

const componentSourceTotal = rows.reduce((sum, row) => sum + row.sourceFileCount, 0);
const testTotal = rows.reduce((sum, row) => sum + row.testFileCount, 0);
const compatibilityPackages = [
  {
    name: 'react-calendar-compat',
    components: ['Calendar', 'CalendarDay', 'CalendarDayGrid', 'CalendarMonth', 'CalendarYear'],
    reason: 'Calendar and its public picker parts are outside the react-components umbrella.',
  },
  {
    name: 'react-datepicker-compat',
    components: ['DatePicker'],
    reason: 'DatePicker is published separately and composes Calendar, Input, and positioning.',
  },
  {
    name: 'react-timepicker-compat',
    components: ['TimePicker'],
    reason: 'TimePicker is published separately and composes Combobox with time validation.',
  },
];
const compatibilityRows = compatibilityPackages.map(target => {
  const packageRoot = path.join(reactComponentsRoot, target.name);
  const packageJson = path.join(packageRoot, 'library/package.json');
  if (!fs.existsSync(packageJson)) throw new Error(`Missing compatibility package: ${target.name}`);
  const pkg = JSON.parse(fs.readFileSync(packageJson, 'utf8'));
  const files = listFiles(path.join(packageRoot, 'library/src'));
  const sourceFiles = files.filter(file => /\.tsx?$/.test(file));
  const tests = files.filter(file => /\.(?:test|spec)\.tsx?$/.test(file));
  return { ...target, version: pkg.version, sourceFileCount: sourceFiles.length, testFileCount: tests.length };
});
const lines = [
  '# Fluent UI React source audit',
  '',
  `The source reference is Microsoft's Fluent UI repository at commit \`${sha}\` (Storybook ${catalog.metadata.fluentPackageVersion}). The checkout used to produce this inventory is research-only and is not a crate dependency. Production stays Rust/GPUI; no React, TypeScript, Node runtime, HTML, or webview is included.`,
  '',
  `The Storybook catalog has ${catalog.componentCount} docs entries and ${catalog.storyCount} stories. The mapped React packages contain ${componentSourceTotal} component source files and ${testTotal} test files across those packages. Each docs entry maps to its package spec (when present), implementation modules, and tests below. The indexed docs entries are a reference inventory, not an implementation parity claim.`,
  '',
  `The umbrella package \`@fluentui/react-components@${apiInventory.umbrellaVersion}\` re-exports ${apiInventory.componentCount} public component implementations from ${new Set(apiInventory.components.map(component => component.package)).size} packages. \`data/react_component_api_catalog.json\` indexes each implementation, its props type when present, and package tests. These component APIs include composable parts with no standalone Storybook docs page.`,
  '',
  '| Fluent docs entry | React package | Package version | Source spec | Component source files | Test files | Source modules |',
  '| --- | --- | ---: | --- | ---: | ---: | --- |',
  ...rows.map(row => `| ${markdownCell(row.title)} | \`${row.packageName}\` | ${row.version} | \`${row.spec}\` | ${row.sourceFileCount} | ${row.testFileCount} | ${markdownCell(row.modules || '—')} |`),
  '',
  '## Additional desktop compatibility components',
  '',
  'Calendar, DatePicker, and TimePicker are public Microsoft Fluent packages but are not re-exported by `@fluentui/react-components` and have no entries in its 68-page Storybook index. Their stable compatibility packages are audited separately; the exported calendar parts are included because consumers can compose them directly.',
  '',
  '| Package | Version | Public UI components in scope | Source files | Test files | Scope note |',
  '| --- | ---: | --- | ---: | ---: | --- |',
  ...compatibilityRows.map(row => `| \`@fluentui/${row.name}\` | ${row.version} | ${row.components.join(', ')} | ${row.sourceFileCount} | ${row.testFileCount} | ${markdownCell(row.reason)} |`),
  '',
  '## Port status',
  '',
  'This audit points to the full React implementation, specs, and tests; it does not copy React into this crate. A component is marked implemented only when its Rust/GPUI anatomy and user-visible behavior exist in native code. Catalog wrappers and Storybook story names are not counted as ports. See [COMPONENT_COVERAGE.md](COMPONENT_COVERAGE.md) for native implementation status.',
  '',
  '## Public React component inventory',
  '',
  `The source-level inventory is generated from \`${apiInventory.exportSource}\` at the pinned commit. It includes ${apiInventory.componentCount} component implementations that the umbrella package publicly re-exports; this is broader than the ${catalog.componentCount}-page Storybook list.`,
  '',
  'The desktop compatibility packages listed above are separate source baselines and are not counted among those 199 exports.',
  '',
  'For component-level source paths reviewed for interactions, see [REACT_SOURCE_REVIEW.md](REACT_SOURCE_REVIEW.md).',
  '',
  '',
  '## Combobox source paths reviewed',
  '',
  `- \`packages/react-components/react-combobox/library/docs/Spec.md\``,
  `- \`packages/react-components/react-combobox/library/src/components/Combobox/useCombobox.tsx\``,
  `- \`packages/react-components/react-combobox/library/src/components/Combobox/useInputTriggerSlot.ts\``,
  `- \`packages/react-components/react-combobox/library/src/components/Dropdown/useDropdown.tsx\``,
  `- \`packages/react-components/react-combobox/library/src/components/Dropdown/useButtonTriggerSlot.ts\``,
  `- \`packages/react-components/react-combobox/library/src/components/Option/useOption.tsx\``,
  `- \`packages/react-components/react-combobox/library/src/utils/useComboboxBaseState.ts\``,
  `- \`packages/react-components/react-combobox/library/src/utils/useSelection.ts\``,
  `- \`packages/react-components/react-combobox/library/src/utils/dropdownKeyActions.ts\``,
  '',
  '## Accordion source paths reviewed',
  '',
  `- \`packages/react-components/react-accordion/library/docs/Spec.md\``,
  `- \`packages/react-components/react-accordion/library/src/components/Accordion/useAccordion.ts\``,
  `- \`packages/react-components/react-accordion/library/src/components/AccordionItem/useAccordionItem.ts\``,
  `- \`packages/react-components/react-accordion/library/src/components/AccordionHeader/useAccordionHeader.tsx\``,
  `- \`packages/react-components/react-accordion/library/src/components/Accordion/useAccordionContextValues.ts\``,
  `- \`packages/react-components/react-accordion/library/src/components/AccordionItem/useAccordionItemContextValues.ts\``,
  '',
  '## Overflow source paths reviewed',
  '',
  `- \`packages/react-components/priority-overflow/src/overflowManager.ts\``,
  `- \`packages/react-components/priority-overflow/src/priorityQueue.ts\``,
  `- \`packages/react-components/react-overflow/library/src/components/Overflow/useOverflow.ts\``,
  `- \`packages/react-components/react-overflow/library/src/components/Overflow/Overflow.types.ts\``,
  `- \`packages/react-components/react-overflow/library/src/components/OverflowItem/useOverflowItem.ts\``,
  `- \`packages/react-components/react-overflow/library/src/components/OverflowItem/OverflowItem.types.ts\``,
  `- \`packages/react-components/react-overflow/library/src/components/OverflowDivider/OverflowDivider.tsx\``,
  `- \`packages/react-components/react-overflow/library/src/components/OverflowReorderObserver/OverflowReorderObserver.tsx\``,
  `- \`packages/react-components/react-overflow/library/src/useOverflowContainer.ts\``,
  '',
  '## Numeric control source paths reviewed',
  '',
  `- \`packages/react-components/react-slider/library/src/components/Slider/useSlider.ts\``,
  `- \`packages/react-components/react-slider/library/src/components/Slider/useSliderState.tsx\``,
  `- \`packages/react-components/react-spinbutton/library/src/components/SpinButton/useSpinButton.tsx\``,
  `- \`packages/react-components/react-spinbutton/library/src/utils/precision.ts\``,
  `- \`packages/react-components/react-spinbutton/library/src/utils/clamp.ts\``,
  `- \`packages/react-components/react-spinbutton/library/src/utils/getBound.ts\``,
  '',
  '## Text input source paths reviewed',
  '',
  `- \`packages/react-components/react-input/library/src/components/Input/useInput.ts\``,
  `- \`packages/react-components/react-search/library/src/components/SearchBox/useSearchBox.tsx\``,
  `- \`packages/react-components/react-textarea/library/src/components/Textarea/useTextarea.ts\``,
  `- \`packages/react-components/react-field/library/src/components/Field/useField.tsx\``,
  '',
];

fs.writeFileSync(path.join(crate, 'docs/UPSTREAM_REACT_AUDIT.md'), lines.join('\n'));
console.log(`Wrote docs/UPSTREAM_REACT_AUDIT.md (${rows.length} docs entries; ${apiInventory.componentCount} public components; ${componentSourceTotal} mapped implementation files; ${testTotal} mapped test files).`);
