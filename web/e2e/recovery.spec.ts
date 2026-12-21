import { expect, test } from '@playwright/test';

test('validates the edited snapshot before replay and displays progress', async ({ page }) => {
  let submitted: unknown;
  await page.route('**/api/recovery/sessions**', async route => {
    const req = route.request(); const url = new URL(req.url());
    if (url.pathname.endsWith('/sessions') && req.method() === 'POST') return route.fulfill({json:{id:'session', total:1}});
    if (url.pathname.endsWith('/validate')) {
      submitted = req.postDataJSON();
      return route.fulfill({json:{stage_id:'verified', valid:1, errors:[], preview:[{id:1,fields:[{name:'id',type:'Integer',value:'2'}]}], preview_truncated:false}});
    }
    if (url.pathname.endsWith('/execute')) {
      expect(req.postDataJSON()).toEqual({stage_id:'verified'});
      return route.fulfill({json:{accepted:true}});
    }
    if (url.pathname.endsWith('/status')) return route.fulfill({json:{job:{running:false,total:1,processed:1,succeeded:1,failed:0,error:null,errors:[]}}});
    if (req.method() === 'DELETE') return route.fulfill({status:204});
    return route.fulfill({json:{items:[{id:1,step:'cast',reason:'invalid integer',fields:[{name:'id',type:'String',value:'bad'}]}],next_after:1,total:1}});
  });
  await page.goto('/#/recovery');
  await page.getByLabel('Run directory').fill('/run');
  await page.getByLabel('Pipeline path').fill('/pipeline.toml');
  await page.getByRole('button', {name:'Open', exact:true}).click();
  await page.getByLabel('id (String)').fill('2');
  await page.getByRole('button', {name:'Validate', exact:true}).click();
  await expect(page.getByText('#1: id=2')).toBeVisible();
  expect(submitted).toEqual({corrections:[{id:1,changes:[['id','2']]}]});
  await page.getByRole('button', {name:'Replay validated rows'}).click();
  await expect(page.getByText('Processed: 1/1 · Succeeded: 1 · Failed: 0')).toBeVisible();
});

test('replays real SQLite rejects through the server without duplicate rows', async ({ page }) => {
  const { execFileSync, spawnSync } = await import('node:child_process');
  const { mkdtempSync, rmSync, writeFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const dir = mkdtempSync(join(tmpdir(), 'hoppin-ui-recovery-'));
  const database = join(dir, 'data.db');
  const pipeline = join(dir, 'pipeline.toml');
  const run = join(dir, 'run');
  const binary = process.env.HOPPIN_BIN ?? resolve('..', 'target', 'debug', process.platform === 'win32' ? 'hoppin.exe' : 'hoppin');
  const sqlite = (sql: string) => execFileSync('python3', ['-c', 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); r=c.execute(sys.argv[2]); print(r.fetchall()); c.commit()', database, sql], {encoding:'utf8'}).trim();
  try {
    sqlite('CREATE TABLE result (id INTEGER PRIMARY KEY)');
    writeFileSync(join(dir, 'input.csv'), 'id\n1\nbad\nworse\n');
    writeFileSync(pipeline, `name = "ui recovery"\n[[steps]]\nname = "input"\ntype = "csv-input"\nfile = "input.csv"\n[[steps]]\nname = "cast"\ntype = "cast"\ncolumns = { id = "integer" }\n[[steps]]\nname = "output"\ntype = "db-output"\nurl = 'sqlite://${database}?mode=rwc'\ntable = "result"\n`);
    const initial = spawnSync(binary, ['run', '--recoverable', run, pipeline], {encoding:'utf8'});
    expect(initial.status, `${initial.stdout}\n${initial.stderr}`).toBe(2);
    expect(sqlite('SELECT id FROM result ORDER BY id')).toBe('[(1,)]');
    await page.goto('/#/recovery');
    await page.getByLabel('Run directory').fill(run);
    await page.getByLabel('Pipeline path').fill(pipeline);
    await page.getByRole('button', {name:'Open', exact:true}).click();
    await expect(page.locator('article')).toHaveCount(2);
    await page.locator('article').nth(0).getByRole('textbox').fill('2');
    await page.locator('article').nth(1).getByRole('textbox').fill('still bad');
    await page.getByRole('button', {name:'Validate', exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 1'})).toBeVisible();
    expect(sqlite('SELECT id FROM result ORDER BY id')).toBe('[(1,)]');
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 1/1 · Succeeded: 1 · Failed: 0')).toBeVisible();
    expect(sqlite('SELECT id FROM result ORDER BY id')).toBe('[(1,), (2,)]');
    await page.locator('article').nth(1).getByRole('textbox').fill('3');
    await page.getByRole('button', {name:'Validate', exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible();
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 2/2 · Succeeded: 2 · Failed: 0')).toBeVisible();
    expect(sqlite('SELECT id FROM result ORDER BY id')).toBe('[(1,), (2,), (3,)]');
    await page.getByRole('button', {name:'Close', exact:true}).click();
  } finally {
    rmSync(dir, {recursive:true, force:true});
  }
});

test('bulk replays 10,000 of 100,000 rejects through the GUI', async ({ page }) => {
  test.skip(process.env.HOPPIN_RECOVERY_BULK_E2E !== '1', 'opt-in large recovery test');
  test.setTimeout(600_000);
  const { execFileSync, spawnSync } = await import('node:child_process');
  const { mkdtempSync, rmSync, writeFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const dir = mkdtempSync(join(tmpdir(), 'hoppin-ui-recovery-bulk-'));
  const database = join(dir, 'data.db'), pipeline = join(dir, 'pipeline.toml'), run = join(dir, 'run');
  const binary = process.env.HOPPIN_BIN ?? resolve('..', 'target', 'debug', process.platform === 'win32' ? 'hoppin.exe' : 'hoppin');
  const sqlite = (sql: string) => execFileSync('python3', ['-c', 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); r=c.execute(sys.argv[2]); print(r.fetchall()); c.commit()', database, sql], {encoding:'utf8'}).trim();
  try {
    sqlite('CREATE TABLE result (id INTEGER PRIMARY KEY)');
    writeFileSync(join(dir, 'input.csv'), `id\n0\n${'bad\n'.repeat(100_000)}`);
    writeFileSync(pipeline, `name = "bulk ui recovery"\n[[steps]]\nname = "input"\ntype = "csv-input"\nfile = "input.csv"\n[[steps]]\nname = "cast"\ntype = "cast"\ncolumns = { id = "integer" }\n[[steps]]\nname = "output"\ntype = "db-output"\nurl = 'sqlite://${database}?mode=rwc'\ntable = "result"\n`);
    const initial = spawnSync(binary, ['run', '--recoverable', run, pipeline], {encoding:'utf8'});
    expect(initial.status, `${initial.stdout}\n${initial.stderr}`).toBe(2);
    await page.goto('/#/recovery');
    await page.getByLabel('Run directory').fill(run);
    await page.getByLabel('Pipeline path').fill(pipeline);
    await page.getByRole('button', {name:'Open', exact:true}).click();
    await expect(page.getByText('0–100 / 100000', {exact:false})).toBeVisible();
    const corrections = Array.from({length:10_000}, (_, i) => ({id:i+1,set:{id:String(i+1)}}));
    await page.getByLabel('Import corrections JSON').setInputFiles({name:'corrections.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(corrections))});
    await expect(page.getByText('Edited rows: 10000', {exact:false})).toBeVisible();
    await page.getByRole('button', {name:'Validate', exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:120_000});
    expect(sqlite('SELECT COUNT(*) FROM result')).toBe('[(1,)]');
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 10000/10000 · Succeeded: 10000 · Failed: 0')).toBeVisible({timeout:300_000});
    expect(sqlite('SELECT COUNT(*), COUNT(DISTINCT id), MIN(id), MAX(id) FROM result')).toBe('[(10001, 10001, 0, 10000)]');
    await page.getByRole('button', {name:'Validate', exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:120_000});
    const replayFinished = page.waitForResponse(async response => {
      if (!response.url().endsWith('/status') || !response.ok()) return false;
      const body = await response.json();
      return body.job?.running === false && body.job?.processed === 10_000;
    }, {timeout:300_000});
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await replayFinished;
    await expect(page.getByText('Processed: 10000/10000 · Succeeded: 10000 · Failed: 0')).toBeVisible({timeout:300_000});
    expect(sqlite('SELECT COUNT(*), COUNT(DISTINCT id), MIN(id), MAX(id) FROM result')).toBe('[(10001, 10001, 0, 10000)]');
    await page.getByRole('button', {name:'Close', exact:true}).click();
  } finally { rmSync(dir, {recursive:true, force:true}); }
});

test('recovers a GUI replay after killing the server process', async ({ page }) => {
  test.skip(process.env.HOPPIN_RECOVERY_KILL_E2E !== '1', 'opt-in process termination test');
  test.setTimeout(300_000);
  const { execFileSync, spawn, spawnSync } = await import('node:child_process');
  const { mkdtempSync, rmSync, writeFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const net = await import('node:net');
  const dir = mkdtempSync(join(tmpdir(), 'hoppin-ui-recovery-kill-'));
  const database = join(dir, 'data.db'), pipeline = join(dir, 'pipeline.toml'), run = join(dir, 'run');
  const binary = process.env.HOPPIN_BIN ?? resolve('..', 'target', 'debug', 'hoppin');
  const sqlite = (sql: string) => execFileSync('python3', ['-c', 'import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); r=c.execute(sys.argv[2]); print(r.fetchall()); c.commit()', database, sql], {encoding:'utf8'}).trim();
  const socket = net.createServer();
  await new Promise<void>(resolve => socket.listen(0, '127.0.0.1', resolve));
  const port = (socket.address() as import('node:net').AddressInfo).port;
  await new Promise<void>((resolve, reject) => socket.close(error => error ? reject(error) : resolve()));
  const base = `http://127.0.0.1:${port}`;
  let server: import('node:child_process').ChildProcess | undefined;
  const start = async () => {
    server = spawn(binary, ['serve','--port',String(port),'--no-keychain'], {cwd:dir,stdio:'ignore'});
    await expect.poll(async () => {
      try { return (await fetch(`${base}/api/health`)).ok; } catch { return false; }
    }, {timeout:30_000}).toBe(true);
  };
  const stop = async () => {
    if (!server || server.exitCode !== null || server.signalCode !== null) return;
    const child = server; const exited = new Promise<void>(resolve => child.once('exit', () => resolve()));
    child.kill('SIGKILL'); await exited;
  };
  try {
    sqlite('CREATE TABLE result (id INTEGER PRIMARY KEY)');
    writeFileSync(join(dir, 'input.csv'), `id\n0\n${'bad\n'.repeat(3000)}`);
    writeFileSync(pipeline, `name = "kill ui recovery"\n[[steps]]\nname = "input"\ntype = "csv-input"\nfile = "input.csv"\n[[steps]]\nname = "cast"\ntype = "cast"\ncolumns = { id = "integer" }\n[[steps]]\nname = "output"\ntype = "db-output"\nurl = 'sqlite://${database}?mode=rwc'\ntable = "result"\n`);
    const initial = spawnSync(binary, ['run','--recoverable',run,pipeline], {encoding:'utf8'});
    expect(initial.status, `${initial.stdout}\n${initial.stderr}`).toBe(2);
    const corrections = Array.from({length:3000}, (_, i) => ({id:i+1,set:{id:String(i+1)}}));
    const open = async () => {
      await page.goto(`${base}/#/recovery`);
      await page.reload();
      await page.getByLabel('Run directory').fill(run);
      await page.getByLabel('Pipeline path').fill(pipeline);
      await page.getByRole('button', {name:'Open',exact:true}).click();
      await page.getByLabel('Import corrections JSON').setInputFiles({name:'corrections.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(corrections))});
      await expect(page.getByText('Edited rows: 3000', {exact:false})).toBeVisible();
      await page.getByRole('button', {name:'Validate',exact:true}).click();
      await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:60_000});
      await page.getByRole('button', {name:'Replay validated rows'}).click();
    };
    await start(); await open();
    await expect.poll(() => Number(sqlite('SELECT COUNT(*) FROM result').match(/\d+/)?.[0]), {timeout:30_000, intervals:[50]}).toBeGreaterThan(1);
    const before = Number(sqlite('SELECT COUNT(*) FROM result').match(/\d+/)?.[0]);
    expect(before).toBeLessThan(3001);
    await stop();
    await start();
    await expect(page.getByText('The session is no longer available.', {exact:false})).toBeVisible({timeout:30_000});
    await page.getByRole('button', {name:'Open',exact:true}).click();
    await expect(page.getByText('Edited rows: 3000', {exact:false})).toBeVisible();
    await page.getByRole('button', {name:'Validate',exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:60_000});
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 3000/3000 · Succeeded: 3000 · Failed: 0')).toBeVisible({timeout:180_000});
    expect(sqlite('SELECT COUNT(*), COUNT(DISTINCT id), MIN(id), MAX(id) FROM result')).toBe('[(3001, 3001, 0, 3000)]');
    await page.getByRole('button', {name:'Close',exact:true}).click();
  } finally { await stop(); rmSync(dir, {recursive:true, force:true}); }
});

test('keeps edits when an idle recovery session expires', async ({ page }) => {
  let opened = 0; let expired = false;
  await page.route('**/api/recovery/sessions**', async route => {
    const request = route.request(); const url = new URL(request.url());
    if (url.pathname.endsWith('/sessions') && request.method() === 'POST') return route.fulfill({json:{id:`session${++opened}`,total:1}});
    if (expired && opened === 1) return route.fulfill({status:404,body:'recovery session not found'});
    if (request.method() === 'DELETE') return route.fulfill({status:204});
    return route.fulfill({json:{items:[{id:1,step:'cast',reason:'invalid integer',fields:[{name:'id',type:'String',value:'bad'}]}],next_after:1,total:1}});
  });
  await page.goto('/#/recovery');
  await page.getByLabel('Run directory').fill('/run');
  await page.getByLabel('Pipeline path').fill('/pipeline.toml');
  await page.getByRole('button', {name:'Open',exact:true}).click();
  await page.getByLabel('id (String)').fill('2');
  expired = true;
  await page.getByRole('button', {name:'Filter',exact:true}).click();
  await expect(page.getByRole('alert')).toContainText('The session is no longer available.');
  await page.getByRole('button', {name:'Open',exact:true}).click();
  await expect(page.getByLabel('id (String)')).toHaveValue('2');
  await expect(page.getByText('Edited rows: 1', {exact:false})).toBeVisible();
});

test('replays rejected rows through the GUI into real PostgreSQL', async ({ page }) => {
  const url = process.env.HOPPIN_TEST_POSTGRES_URL;
  test.skip(!url, 'HOPPIN_TEST_POSTGRES_URL is not set');
  if (!url) return;
  const { execFileSync, spawnSync } = await import('node:child_process');
  const { mkdtempSync, rmSync, writeFileSync, readFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const dir = mkdtempSync(join(tmpdir(), 'hoppin-ui-recovery-pg-'));
  const pipeline = join(dir, 'pipeline.toml'), run = join(dir, 'run');
  const table = `hoppin_ui_recovery_${process.pid}`;
  const binary = process.env.HOPPIN_BIN ?? resolve('..', 'target', 'debug', 'hoppin');
  const sql = (query: string) => execFileSync('psql', [url, '-XAtq', '-c', query], {encoding:'utf8'}).trim();
  try {
    sql(`CREATE TABLE ${table} (id INTEGER PRIMARY KEY)`);
    writeFileSync(join(dir, 'input.csv'), 'id\n1\nbad\nworse\n');
    writeFileSync(pipeline, `name = "ui recovery postgres"\n[[steps]]\nname = "input"\ntype = "csv-input"\nfile = "input.csv"\n[[steps]]\nname = "cast"\ntype = "cast"\ncolumns = { id = "integer" }\n[[steps]]\nname = "output"\ntype = "db-output"\nurl = ${JSON.stringify(url)}\ntable = "${table}"\n`);
    const initial = spawnSync(binary, ['run','--recoverable',run,pipeline], {encoding:'utf8'});
    expect(initial.status, `${initial.stdout}\n${initial.stderr}`).toBe(2);
    expect(sql(`SELECT COUNT(*) FROM ${table}`)).toBe('1');
    await page.goto('/#/recovery');
    await page.getByLabel('Run directory').fill(run);
    await page.getByLabel('Pipeline path').fill(pipeline);
    await page.getByRole('button', {name:'Open',exact:true}).click();
    await expect(page.locator('article')).toHaveCount(2);
    await page.locator('article').nth(0).getByRole('textbox').fill('2');
    await page.locator('article').nth(1).getByRole('textbox').fill('3');
    await page.getByRole('button', {name:'Validate',exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible();
    expect(sql(`SELECT COUNT(*) FROM ${table}`)).toBe('1');
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 2/2 · Succeeded: 2 · Failed: 0')).toBeVisible();
    expect(sql(`SELECT string_agg(id::text, ',' ORDER BY id) FROM ${table}`)).toBe('1,2,3');
    await page.getByRole('button', {name:'Validate',exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible();
    const replayFinished = page.waitForResponse(async response => {
      if (!response.url().endsWith('/status') || !response.ok()) return false;
      const body = await response.json(); return body.job?.running === false && body.job?.processed === 2;
    });
    await page.getByRole('button', {name:'Replay validated rows'}).click(); await replayFinished;
    expect(sql(`SELECT COUNT(*) || ',' || COUNT(DISTINCT id) FROM ${table}`)).toBe('3,3');
    await page.getByRole('button', {name:'Close',exact:true}).click();
  } finally {
    try {
      const manifest = JSON.parse(readFileSync(join(run,'ready.json'), 'utf8'));
      if (/^[0-9a-f]{32}$/.test(manifest.run_id)) sql(`DELETE FROM hoppin_recovery_commits WHERE marker LIKE '${manifest.run_id}:%'`);
    } catch { /* The run may have failed before publishing its manifest. */ }
    sql(`DROP TABLE IF EXISTS ${table}`);
    rmSync(dir, {recursive:true, force:true});
  }
});

test('recovers a PostgreSQL GUI replay after killing the server', async ({ page }) => {
  const url = process.env.HOPPIN_TEST_POSTGRES_URL;
  test.skip(!url || process.env.HOPPIN_RECOVERY_KILL_PG_E2E !== '1', 'opt-in PostgreSQL process termination test');
  if (!url) return;
  test.setTimeout(300_000);
  const { execFileSync, spawn, spawnSync } = await import('node:child_process');
  const { mkdtempSync, rmSync, writeFileSync, readFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const net = await import('node:net');
  const dir = mkdtempSync(join(tmpdir(), 'hoppin-ui-recovery-kill-'));
  const pipeline = join(dir, 'pipeline.toml'), run = join(dir, 'run');
  const table = `hoppin_ui_kill_${process.pid}`;
  const binary = process.env.HOPPIN_BIN ?? resolve('..', 'target', 'debug', 'hoppin');
  const postgres = (query: string) => execFileSync('psql', [url, '-XAtq', '-c', query.replace(/\bresult\b/g, table)], {encoding:'utf8'}).trim();
  const socket = net.createServer();
  await new Promise<void>(resolve => socket.listen(0, '127.0.0.1', resolve));
  const port = (socket.address() as import('node:net').AddressInfo).port;
  await new Promise<void>((resolve, reject) => socket.close(error => error ? reject(error) : resolve()));
  const base = `http://127.0.0.1:${port}`;
  let server: import('node:child_process').ChildProcess | undefined;
  const start = async () => {
    server = spawn(binary, ['serve','--port',String(port),'--no-keychain'], {cwd:dir,stdio:'ignore'});
    await expect.poll(async () => {
      try { return (await fetch(`${base}/api/health`)).ok; } catch { return false; }
    }, {timeout:30_000}).toBe(true);
  };
  const stop = async () => {
    if (!server || server.exitCode !== null || server.signalCode !== null) return;
    const child = server; const exited = new Promise<void>(resolve => child.once('exit', () => resolve()));
    child.kill('SIGKILL'); await exited;
  };
  try {
    postgres('CREATE TABLE result (id INTEGER PRIMARY KEY)');
    writeFileSync(join(dir, 'input.csv'), `id\n0\n${'bad\n'.repeat(500)}`);
    writeFileSync(pipeline, `name = "kill ui recovery"\n[[steps]]\nname = "input"\ntype = "csv-input"\nfile = "input.csv"\n[[steps]]\nname = "cast"\ntype = "cast"\ncolumns = { id = "integer" }\n[[steps]]\nname = "output"\ntype = "db-output"\nurl = ${JSON.stringify(url)}\ntable = "${table}"\n`);
    const initial = spawnSync(binary, ['run','--recoverable',run,pipeline], {encoding:'utf8'});
    expect(initial.status, `${initial.stdout}\n${initial.stderr}`).toBe(2);
    const corrections = Array.from({length:500}, (_, i) => ({id:i+1,set:{id:String(i+1)}}));
    const open = async () => {
      await page.goto(`${base}/#/recovery`);
      await page.reload();
      await page.getByLabel('Run directory').fill(run);
      await page.getByLabel('Pipeline path').fill(pipeline);
      await page.getByRole('button', {name:'Open',exact:true}).click();
      await page.getByLabel('Import corrections JSON').setInputFiles({name:'corrections.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(corrections))});
      await expect(page.getByText('Edited rows: 500', {exact:false})).toBeVisible();
      await page.getByRole('button', {name:'Validate',exact:true}).click();
      await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:60_000});
      await page.getByRole('button', {name:'Replay validated rows'}).click();
    };
    await start(); await open();
    await expect.poll(() => Number(postgres('SELECT COUNT(*) FROM result')), {timeout:30_000, intervals:[50]}).toBeGreaterThan(1);
    const before = Number(postgres('SELECT COUNT(*) FROM result'));
    expect(before).toBeLessThan(501);
    await stop();
    await start();
    await expect(page.getByText('The session is no longer available.', {exact:false})).toBeVisible({timeout:30_000});
    await page.getByRole('button', {name:'Open',exact:true}).click();
    await expect(page.getByText('Edited rows: 500', {exact:false})).toBeVisible();
    await page.getByRole('button', {name:'Validate',exact:true}).click();
    await expect(page.getByRole('heading', {name:'Validation errors: 0'})).toBeVisible({timeout:60_000});
    await page.getByRole('button', {name:'Replay validated rows'}).click();
    await expect(page.getByText('Processed: 500/500 · Succeeded: 500 · Failed: 0')).toBeVisible({timeout:180_000});
    expect(postgres("SELECT COUNT(*) || ',' || COUNT(DISTINCT id) || ',' || MIN(id) || ',' || MAX(id) FROM result")).toBe('501,501,0,500');
    await page.getByRole('button', {name:'Close',exact:true}).click();
  } finally {
    await stop();
    try {
      const manifest = JSON.parse(readFileSync(join(run, 'ready.json'), 'utf8'));
      if (/^[0-9a-f]{32}$/.test(manifest.run_id)) postgres(`DELETE FROM hoppin_recovery_commits WHERE marker LIKE '${manifest.run_id}:%'`);
    } catch { /* The run may have failed before publishing its manifest. */ }
    postgres(`DROP TABLE IF EXISTS ${table}`); rmSync(dir, {recursive:true, force:true});
  }
});
