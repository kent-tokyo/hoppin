// Starts `hoppin serve` in e2e/.work with the sample files the tests use
// (never touching this computer's credential store).
import { spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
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

// A stand-in for the Claude API: asked to change something, it renames the
// output file through a tool call; then it says what it did.
const ai = createServer((req, res) => {
  let body = '';
  req.on('data', (d) => (body += d));
  req.on('end', () => {
    if (req.url.startsWith('/v1/models')) {
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ data: [{ id: 'claude-opus-5-6', display_name: 'Claude Opus 5.6' }] }));
      return;
    }
    const last = JSON.parse(body).messages.at(-1);
    const done = Array.isArray(last.content) && last.content[0].type === 'tool_result';
    const events = done
      ? [
          { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } },
          { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: '出力先を変えました。' } },
          { type: 'message_delta', delta: { stop_reason: 'end_turn' } },
        ]
      : [
          { type: 'content_block_start', index: 0, content_block: { type: 'tool_use', id: 't1', name: 'edit_definition', input: {} } },
          { type: 'content_block_delta', index: 0, delta: { type: 'input_json_delta', partial_json: JSON.stringify({ old: '"out.csv"', new: '"ai.csv"' }) } },
          { type: 'message_delta', delta: { stop_reason: 'tool_use' } },
        ];
    res.setHeader('content-type', 'text/event-stream');
    res.end(events.map((e) => `event: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`).join(''));
  });
});
const port = Number(process.argv[2] ?? '4590');
ai.listen(port + 1, '127.0.0.1');

const env = { ...process.env, ANTHROPIC_BASE_URL: `http://127.0.0.1:${port + 1}` };
delete env.ANTHROPIC_API_KEY;
delete env.OPENAI_API_KEY;
const child = spawn(bin, ['serve', '--port', String(port), '--no-keychain'], { cwd: work, stdio: 'inherit', env });
child.on('exit', (code) => process.exit(code ?? 1));
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => child.kill(sig));
