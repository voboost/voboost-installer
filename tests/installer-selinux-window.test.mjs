import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { mkdtempSync, writeFileSync, readFileSync, rmSync, existsSync } from 'node:fs';
import { spawn, spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const source = readFileSync(new URL('../src-tauri/src/commands/installer-selinux-window.sh', import.meta.url), 'utf8');

function killWindow(child) {
  try { process.kill(-child.pid, 'SIGKILL'); } catch (error) { if (error.code !== 'ESRCH') throw error; }
}

async function fixture(run, options = {}) {
  const dir = mkdtempSync(join(process.cwd(), 'test-window-'));
  const file = (name, body) => writeFileSync(join(dir, name), `#!/bin/sh\n${body}\n`, { mode: 0o700 });
  file('id', 'printf "0\\n"');
  file('getenforce', 'cat "$STATE"');
  file('setenforce', 'printf "%s\\n" "$1" >> "$LOG"; if [ "$1" = 1 ] && [ "${FAIL_ONE:-}" = yes ]; then exit 1; fi; if [ "$1" = 1 ] && [ -f "$FAIL_MARKER" ] && [ "$(cat "$STATE")" = Permissive ]; then exit 1; fi; if [ "$1" = 1 ]; then echo Enforcing > "$STATE"; else echo Permissive > "$STATE"; fi');
  file('sleep', 'exec /bin/sleep "$TEST_SLEEP"');
  file('stat', 'printf "0:0:700\\n"');
  writeFileSync(join(dir, 'state'), 'Enforcing\n');
  if (options.failRestore) writeFileSync(join(dir, 'fail'), '1');
  const testSource = source.replace(/owner_identity\(\) \{[\s\S]*?owner=\$\$/m, () => 'owner_identity() { printf "1\\n"; }\nowner_alive() { kill -0 "$owner" 2>/dev/null; }\nowner=$$');
  const script = testSource.replace('PATH=/system/bin:/system/xbin', `PATH=${dir}:/bin:/usr/bin`).replace('/data/local/tmp/voboost-installer-window', `${dir}/voboost-installer-window`).replace('remaining=600', 'remaining=4');
  const child = spawn('/bin/sh', ['-c', script], {
    env: { ...process.env, STATE: join(dir, 'state'), LOG: join(dir, 'log'), TEST_SLEEP: options.sleep || '0.03', FAIL_ONE: options.failOne || '', FAIL_MARKER: join(dir, 'fail') },
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: true,
  });
  let output = '';
  let errors = '';
  child.stderr.on('data', data => { errors += data; });
  child.stdout.on('data', data => { output += data; });
  const exited = new Promise(resolve => child.on('exit', code => resolve(code)));
  const waitReady = async () => {
    for (let i = 0; i < 2000 && child.exitCode === null && !output.includes('VOBOOST_INSTALLER_WINDOW_READY\n'); i++) await delay(5);
    assert.match(output, /VOBOOST_INSTALLER_WINDOW_READY\n/, `exit=${child.exitCode} stderr=${errors}`);
  };
  try {
    await run({ child, exited, waitReady, dir, script, env: child.spawnargs && { ...process.env, STATE: join(dir, 'state'), LOG: join(dir, 'log'), TEST_SLEEP: options.sleep || '0.03' }, output: () => output });
  } finally {
    killWindow(child);
    child.stdin.destroy(); child.stdout.destroy(); child.stderr.destroy();
    await exited;
    rmSync(dir, { recursive: true, force: true });
  }
}

test('EOF restores Enforcing and acknowledges readback', async () => {
  await fixture(async ({ child, exited, waitReady, dir, output }) => {
    await waitReady();
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Permissive');
    child.stdin.end();
    assert.equal(await exited, 0);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Enforcing');
    assert.match(output(), /VOBOOST_INSTALLER_WINDOW_ENFORCING\n/);
    assert.deepEqual(readFileSync(join(dir, 'log'), 'utf8').trim().split('\n'), ['1', '0', '1']);
    await delay(250);
    assert.deepEqual(readFileSync(join(dir, 'log'), 'utf8').trim().split('\n'), ['1', '0', '1']);
  });
});

test('preflight failure never opens a Permissive window', async () => {
  await fixture(async ({ exited, dir, output }) => {
    assert.equal(await exited, 73);
    assert.doesNotMatch(output(), /READY/);
    assert.deepEqual(readFileSync(join(dir, 'log'), 'utf8').trim().split('\n'), ['1']);
  }, { failOne: 'yes' });
});

test('watchdog restores after owner is killed', async () => {
  await fixture(async ({ child, exited, waitReady, dir }) => {
    await waitReady();
    child.kill('SIGKILL');
    await exited;
    await delay(1200);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Enforcing');
    assert.equal(existsSync(join(dir, 'voboost-installer-window')), false);
  }, { sleep: '0.15' });
});

test('unexpected input closes the window without reporting success', async () => {
  await fixture(async ({ child, exited, waitReady, dir, output }) => {
    await waitReady();
    child.stdin.end('unexpected\n');
    assert.equal(await exited, 80);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Enforcing');
    assert.doesNotMatch(output(), /VOBOOST_INSTALLER_WINDOW_ENFORCING/);
  });
});

test('watchdog restores at TTL while owner remains connected', async () => {
  await fixture(async ({ child, exited, waitReady, dir, output }) => {
    await waitReady();
    await delay(1200);
    assert.match(output(), /VOBOOST_INSTALLER_WINDOW_EXPIRED\n/);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Enforcing');
    child.stdin.end();
    assert.equal(await exited, 74);
  }, { sleep: '0.15' });
});

test('failed restoration never acknowledges success and watchdog reports failure', async () => {
  await fixture(async ({ child, exited, waitReady, dir, output }) => {
    await waitReady();
    child.stdin.end();
    assert.equal(await exited, 74);
    await delay(800);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Permissive');
    rmSync(join(dir, 'fail'));
    for (let i = 0; i < 200 && existsSync(join(dir, 'voboost-installer-window')); i++) await delay(10);
    assert.equal(existsSync(join(dir, 'voboost-installer-window')), false);
    assert.doesNotMatch(output(), /VOBOOST_INSTALLER_WINDOW_ENFORCING/);
  }, { failRestore: 'yes', sleep: '0.06' });
});

test('second window cannot preflight or change the active lease', async () => {
  await fixture(async ({ child, exited, waitReady, dir, script, env }) => {
    await waitReady();
    const other = spawn('/bin/sh', ['-c', script], { env, stdio: ['pipe', 'pipe', 'pipe'] });
    const code = await new Promise(resolve => other.on('exit', resolve));
    assert.equal(code, 73);
    assert.deepEqual(readFileSync(join(dir, 'log'), 'utf8').trim().split('\n'), ['1', '0']);
    child.stdin.end();
    assert.equal(await exited, 0);
  }, { sleep: '0.2' });
});

test('orphan recovery releases the lease for a new session', async () => {
  await fixture(async ({ child, exited, waitReady, dir, script, env }) => {
    await waitReady();
    child.kill('SIGKILL');
    await exited;
    for (let i = 0; i < 200 && existsSync(join(dir, 'voboost-installer-window')); i++) await delay(10);
    assert.equal(existsSync(join(dir, 'voboost-installer-window')), false);
    assert.equal(readFileSync(join(dir, 'state'), 'utf8').trim(), 'Enforcing');
    const next = spawn('/bin/sh', ['-c', script], { env, stdio: ['pipe', 'pipe', 'pipe'] });
    let output = '';
    next.stdout.on('data', data => { output += data; if (output.includes('READY\n')) next.stdin.end(); });
    const code = await new Promise(resolve => next.on('exit', resolve));
    assert.equal(code, 0);
    assert.match(output, /VOBOOST_INSTALLER_WINDOW_ENFORCING/);
  }, { sleep: '0.15' });
});

test('expired live owner keeps lease until host closes stream', async () => {
  await fixture(async ({ child, exited, waitReady, dir, script, env, output }) => {
    await waitReady();
    for (let i = 0; i < 200 && !output().includes('EXPIRED\n'); i++) await delay(10);
    assert.match(output(), /VOBOOST_INSTALLER_WINDOW_EXPIRED/);
    const other = spawn('/bin/sh', ['-c', script], { env, stdio: ['pipe', 'pipe', 'pipe'] });
    assert.equal(await new Promise(resolve => other.on('exit', resolve)), 73);
    assert.equal(existsSync(join(dir, 'voboost-installer-window')), true);
    child.stdin.end();
    assert.equal(await exited, 74);
    assert.equal(existsSync(join(dir, 'voboost-installer-window')), false);
  }, { sleep: '0.15' });
});

test('owner identity rejects a reused PID with a different kernel start time', () => {
  const dir = mkdtempSync(join(process.cwd(), 'test-owner-'));
  try {
    writeFileSync(join(dir, 'cat'), '#!/bin/sh\nprintf "42 (name with ) spaces) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777\\n"\n', { mode: 0o700 });
    const functions = source.slice(source.indexOf('owner_identity()'), source.indexOf('owner=$$')).replace('test -d "/proc/$owner"', 'test -d "$PROC_FAKE"');
    const check = `${functions}\nowner=42; owner_start=$EXPECTED; owner_alive`;
    for (const [expected, code] of [['777', 0], ['778', 1]]) {
      const result = spawnSync('/bin/sh', ['-c', check], { env: { ...process.env, PATH: `${dir}:/bin:/usr/bin`, PROC_FAKE: dir, EXPECTED: expected } });
      assert.equal(result.status, code, result.stderr.toString());
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
