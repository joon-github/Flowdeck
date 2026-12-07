import { createRequire } from 'node:module';

const command = process.argv[2];
if (process.platform === 'darwin' && (command === 'build' || command === 'bundle')) {
  // The bundler needs the macOS xattr, which supports recursive attribute removal.
  process.env.PATH = process.env.PATH ? `/usr/bin:${process.env.PATH}` : '/usr/bin';
}

const require = createRequire(import.meta.url);
const cli = require.resolve('@tauri-apps/cli/tauri.js');
process.argv[1] = cli;
require(cli);
