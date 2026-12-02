import { cp, mkdir } from 'node:fs/promises';

const dependencies = new URL('../node_modules/', import.meta.url);
const resources = new URL('../src-tauri/language-servers/typescript/', import.meta.url);
const files = [
  ['typescript-language-server/lib/cli.mjs', 'server/cli.mjs'],
  ['typescript-language-server/LICENSE', 'server/LICENSE'],
  ['flowdeck-typescript/lib', 'typescript/lib'],
  ['flowdeck-typescript/package.json', 'typescript/package.json'],
  ['flowdeck-typescript/LICENSE.txt', 'typescript/LICENSE.txt'],
  ['flowdeck-typescript/ThirdPartyNoticeText.txt', 'typescript/ThirdPartyNoticeText.txt'],
];

await mkdir(new URL('server/', resources), { recursive: true });
await mkdir(new URL('typescript/', resources), { recursive: true });
await Promise.all(files.map(([source, target]) => cp(
  new URL(source, dependencies), new URL(target, resources), { recursive: true, dereference: true },
)));
