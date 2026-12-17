// Starts `hoppin serve` in e2e/.work with the sample files the tests use
// (never touching this computer's credential store).
import { spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const work = join(here, '.work');
const exe = process.platform === 'win32' ? 'hoppin.exe' : 'hoppin';
const bin = process.env.HOPPIN_BIN ?? resolve(here, '../../target/debug', exe);

rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
writeFileSync(
  join(work, '売上.csv'),
  '店舗,商品,金額\n東京,りんご,1200\n大阪,みかん,800\n東京,ぶどう,3000\n札幌,りんご,500\n',
);

const child = spawn(bin, ['serve', '--port', process.argv[2] ?? '4590', '--no-keychain'], { cwd: work, stdio: 'inherit' });
child.on('exit', (code) => process.exit(code ?? 1));
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => child.kill(sig));
