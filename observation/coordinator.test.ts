import { strict as assert } from 'node:assert';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
    chmodSync,
    existsSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    rmSync,
    writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { prepareObservation } from '../src/build/observation-helper.ts';

const project = new URL('../', import.meta.url);
const temp = mkdtempSync(join(tmpdir(), 'voboost-coordinator-'));
prepareObservation(
    join(temp, 'prepared'),
    process.env.ANDROID_SDK_ROOT ?? '',
    process.env.JAVA_HOME ?? ''
);
const jar = readFileSync(join(temp, 'prepared/helper.jar'));
const fixture = new URL('observation/fixtures/windows-v1.xml', project).pathname;
const template = readFileSync(new URL('src-tauri/src/commands/ui_snapshot.sh', project), 'utf8');
process.on('exit', () => {
    for (const name of readdirSync(temp)) {
        const path = join(temp, name, 'framework');
        if (existsSync(path)) chmodSync(path, 0o755);
    }
    rmSync(temp, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
});

function setup(scenario: string): { directory: string; script: string; env: NodeJS.ProcessEnv } {
    const directory = mkdtempSync(join(temp, 'case-'));
    const bin = join(directory, 'bin');
    mkdirSync(bin);
    const framework = join(directory, 'framework');
    mkdirSync(framework);
    writeFileSync(join(framework, 'uiautomator.jar'), 'host Android command fixture only');
    chmodSync(framework, 0o555);
    const write = (name: string, body: string): void =>
        writeFileSync(join(bin, name), '#!/bin/sh\n' + body, { mode: 0o700 });
    write('getprop', 'echo 1\n');
    write('getenforce', 'echo Enforcing\n');
    write('id', 'echo 0\n');
    write(
        'date',
        'if test "$1" = +%s.%N; then n=0; test ! -f "$CAPTURE_ROOT/date-count" || n=$(/bin/cat "$CAPTURE_ROOT/date-count"); n=$((n+1)); echo "$n" >"$CAPTURE_ROOT/date-count"; if test "$n" = 1; then echo 1700000000.100000000; else echo 1700000000.900000000; fi; else exec /bin/date "$@"; fi\n'
    );
    write(
        'logcat',
        `test "$#" = 20 && test "\${18}" = UiAutomation:W && test "\${19}" = AccessibilityInteractionClient:E && test "\${20}" = "*:S" || exit 90
for arg in "$@"; do case "$arg" in --pid=*) pid=\${arg#--pid=};; esac; done
printf '%s\\n' "$$" >"$CAPTURE_ROOT/native.pid"
case "$CAPTURE_CASE" in native-cancel) exec /bin/sleep 30;; native-reader-failure) echo 'logcat unsupported' >&2; exit 3;; esac
printf '1700000000.500000 %s %s E AndroidRuntime: NoClassDefFoundError at <clinit>\\n' "$pid" "$pid"
printf '1700000000.500000 %s %s I vm-printf: startup option rejected\\n' "$pid" "$pid"
exit 0\n`
    );
    write(
        'stat',
        'case "$2" in %u) if test "$CAPTURE_CASE" = foreign && test "${3##*/}" = helper.jar; then echo 501; else echo 0; fi;; %a) if test -d "$3"; then echo 700; else echo 600; fi;; *) exit 90;; esac\n'
    );
    write('mktemp', 'exec /usr/bin/mktemp -d "$CAPTURE_ROOT/voboost-ui.XXXXXXXX"\n');
    write('sha256sum', 'exec /usr/bin/shasum -a 256 "$@"\n');
    write(
        'cut',
        'if test "$5" = /proc/uptime; then if test "$CAPTURE_CASE" = deadline && test -f "$CAPTURE_ROOT/child.pid"; then n=0; test ! -f "$CAPTURE_ROOT/clock" || n=$(/bin/cat "$CAPTURE_ROOT/clock"); n=$((n+23)); echo "$n" >"$CAPTURE_ROOT/clock"; echo "$((100+n)).00"; else if test "$CAPTURE_CASE" = deadline; then echo 100.00; else echo "$(/bin/date +%s).00"; fi; fi; else exec /usr/bin/cut "$@"; fi\n'
    );
    write(
        'awk',
        'if test "$2" = /proc/uptime; then value=$(cut -d " " -f 1 /proc/uptime); echo "${value%.*}000"; else exec /usr/bin/awk "$@"; fi\n'
    );
    write(
        'cat',
        `case "$1" in /proc/sys/kernel/random/boot_id) echo cc6dbf5e-1afc-425d-aaa1-fed76b726ab8;; /proc/*/stat)
pid=\${1#/proc/}; pid=\${pid%/stat}
/bin/kill -0 "$pid" 2>/dev/null || exit 1
printf '%s (observation child) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777 0\\n' "$pid";;
*) exec /bin/cat "$@";; esac\n`
    );
    write(
        'app_process',
        `# AOSP9 app_process adds property-derived -Xusejit:true after CLI options.
for arg in "$@"; do if test "$arg" = -Xint; then printf '%s\\n' '-Xusejit:true and -Xint cannot be specified together' >&2; exit 1; fi; done
test "$#" = 5 && test "$1" = -Xnodex2oat && test "$2" = -Xnoimage-dex2oat && test "$3" = -Xnorelocate && test "$4" = /system/bin && test "$5" = ru.voboost.installer.observation.Main || exit 90
printf '%s\\n' "$$" >"$CAPTURE_ROOT/child.pid"
case "$CAPTURE_CASE" in
 native|native-cancel|native-reader-failure) exit 1;;
 partial-failure) printf "private partial" >snapshot.xml; exit 1;;
 unsupported) printf 'linkage unsupported\\n' >&2; exit 1;;
 cancel) exec /bin/sleep 30;;
 deadline) trap "" TERM; exec /bin/sleep 30;;
 symlink) ln -s "$CAPTURE_ROOT/foreign.xml" snapshot.xml;;
 *) /bin/cat "$CAPTURE_XML" >snapshot.xml;;
esac\n`
    );
    writeFileSync(join(directory, 'foreign.xml'), 'foreign bytes remain');
    if (scenario.startsWith('orphan-')) {
        const orphan = join(directory, 'voboost-ui.ABCDEFGH');
        mkdirSync(orphan, { mode: 0o700 });
        const boot =
            scenario === 'orphan-current'
                ? 'cc6dbf5e-1afc-425d-aaa1-fed76b726ab8'
                : 'cc6dbf5e-1afc-425d-aaa1-fed76b726ab7';
        if (scenario !== 'orphan-unmarked')
            writeFileSync(
                join(orphan, 'owner'),
                `voboost-ui-owned-v1 schema=voboost-ui-windows-v1 boot=${boot} directory=voboost-ui.ABCDEFGH\n`,
                { mode: 0o600 }
            );
        writeFileSync(join(orphan, 'helper.jar'), 'old owned bytes', { mode: 0o600 });
        if (scenario === 'orphan-extra')
            writeFileSync(join(orphan, 'foreign.txt'), 'do not delete');
    }
    let script = template
        .replaceAll('/system/framework', framework)
        .replaceAll('/data/local/tmp', directory)
        .replaceAll('/data/dalvik-cache', join(directory, 'cache'))
        .replace('__HELPER_BASE64__', jar.toString('base64'))
        .replace('__HELPER_SIZE__', String(jar.length))
        .replace('__HELPER_SHA256__', createHash('sha256').update(jar).digest('hex'));
    if (scenario === 'digest')
        script = script.replace(createHash('sha256').update(jar).digest('hex'), '0'.repeat(64));
    return {
        directory,
        script,
        env: {
            ...process.env,
            PATH: bin + ':' + process.env.PATH,
            CAPTURE_ROOT: directory,
            CAPTURE_CASE: scenario,
            CAPTURE_XML: fixture,
        },
    };
}

test('actual closed shell admits exact bytes and rejects unsupported, substituted and symlink output', () => {
    for (const scenario of [
        'success',
        'unsupported',
        'native',
        'native-reader-failure',
        'partial-failure',
        'digest',
        'symlink',
        'foreign',
        'deadline',
        'orphan-old',
        'orphan-current',
        'orphan-extra',
        'orphan-unmarked',
    ]) {
        const { directory, script, env } = setup(scenario);
        assert.ok(Buffer.byteLength(script) < 60_000);
        const result = spawnSync('/bin/sh', ['-c', script], { env, timeout: 30000 });
        if (['success', 'orphan-old', 'orphan-current'].includes(scenario)) {
            assert.equal(result.status, 0, `${scenario}: ${result.stderr?.toString()}`);
            assert.deepEqual(result.stdout, readFileSync(fixture));
        } else {
            assert.notEqual(result.status, 0);
            assert.equal(result.stdout.length, 0, scenario + ': failed child output admitted');
            if (scenario === 'native')
                assert.match(result.stderr.toString(), /NoClassDefFoundError at <clinit>/);
            if (scenario === 'native-reader-failure')
                assert.match(result.stderr.toString(), /reader_exit=3/);
            if (scenario === 'deadline')
                assert.match(result.stderr.toString(), /stage=deadline exit=74/);
        }
        assert.equal(readFileSync(join(directory, 'foreign.xml'), 'utf8'), 'foreign bytes remain');
        if (['orphan-current', 'orphan-extra', 'orphan-unmarked'].includes(scenario))
            assert.equal(
                readFileSync(join(directory, 'voboost-ui.ABCDEFGH/helper.jar'), 'utf8'),
                'old owned bytes'
            );
        if (
            !['symlink', 'foreign', 'orphan-current', 'orphan-extra', 'orphan-unmarked'].includes(
                scenario
            )
        )
            assert.ok(!readdirSync(directory).some((name) => name.startsWith('voboost-ui.')));
    }
});

test('cancellation reaps only the captured child and preserves foreign data', async () => {
    const { directory, script, env } = setup('cancel');
    const child = spawn('/bin/sh', ['-c', script], { env, stdio: ['ignore', 'pipe', 'pipe'] });
    let ended = false;
    let stdout = '',
        stderr = '';
    child.stdout.on('data', (bytes: Buffer) => {
        stdout = (stdout + bytes.toString()).slice(-1024);
    });
    child.stderr.on('data', (bytes: Buffer) => {
        stderr = (stderr + bytes.toString()).slice(-4096);
    });
    const completion = new Promise<number | null>((resolve) =>
        child.once('exit', (code) => {
            ended = true;
            resolve(code);
        })
    );
    try {
        const deadline = Date.now() + 5000;
        while (!existsSync(join(directory, 'child.pid')) && !ended && Date.now() < deadline)
            await new Promise((resolve) => setTimeout(resolve, 20));
        assert.ok(
            existsSync(join(directory, 'child.pid')),
            `capture child not ready; coordinator ended=${ended}; stdout=${stdout}; stderr=${stderr}`
        );
        const pid = Number(readFileSync(join(directory, 'child.pid'), 'utf8').trim());
        const cancelled = Date.now();
        assert.ok(Number.isSafeInteger(pid) && pid > 0);
        child.kill('SIGTERM');
        assert.notEqual(await completion, 0);
        assert.ok(
            Date.now() - cancelled < 8000,
            'cancellation must not wait for natural helper exit'
        );
        assert.throws(() => process.kill(pid, 0));
        assert.ok(!readdirSync(directory).some((name) => name.startsWith('voboost-ui.')));
        assert.equal(readFileSync(join(directory, 'foreign.xml'), 'utf8'), 'foreign bytes remain');
    } finally {
        if (!ended) child.kill('SIGTERM');
        await completion;
    }
});

test('cancellation reaps the owned native diagnostic reader', async () => {
    const { directory, script, env } = setup('native-cancel');
    const child = spawn('/bin/sh', ['-c', script], { env, stdio: ['ignore', 'pipe', 'pipe'] });
    const completion = new Promise<number | null>((resolve) => child.once('exit', resolve));
    const deadline = Date.now() + 10000;
    while (!existsSync(join(directory, 'native.pid')) && Date.now() < deadline)
        await new Promise((resolve) => setTimeout(resolve, 20));
    assert.ok(existsSync(join(directory, 'native.pid')));
    const pid = Number(readFileSync(join(directory, 'native.pid'), 'utf8').trim());
    assert.ok(Number.isSafeInteger(pid) && pid > 0);
    child.kill('SIGTERM');
    assert.notEqual(await completion, 0);
    assert.throws(() => process.kill(pid, 0));
    assert.ok(!readdirSync(directory).some((name) => name.startsWith('voboost-ui.')));
});

test('platform JIT default no longer conflicts with the closed launcher', () => {
    const fixed = setup('success');
    const oldScript = fixed.script.replace(
        '-Xnorelocate /system/bin',
        '-Xnorelocate -Xint /system/bin'
    );
    assert.notEqual(oldScript, fixed.script);
    const red = spawnSync('/bin/sh', ['-c', oldScript], { env: fixed.env, timeout: 30000 });
    assert.equal(red.status, 72);
    assert.match(red.stderr.toString(), /-Xusejit:true and -Xint cannot be specified together/);
    const green = spawnSync('/bin/sh', ['-c', fixed.script], { env: fixed.env, timeout: 30000 });
    assert.equal(green.status, 0, green.stderr.toString());
    assert.deepEqual(green.stdout, readFileSync(fixture));
    assert.ok(!readdirSync(fixed.directory).some((name) => name.startsWith('voboost-ui.')));
});

test('helper polling observes completion promptly and keeps absolute deadline and cancellation', () => {
    const loop = template.slice(template.indexOf('while alive; do'), template.indexOf('run_end='));
    assert.ok(loop.includes('sleep 0.05'));
    for (const scenario of ['ready', 'deadline', 'boundary', 'cancel']) {
        const directory = mkdtempSync(join(temp, 'poll-clock-'));
        const clock = join(directory, 'clock');
        writeFileSync(clock, '0');
        const script = `
clock() { /bin/cat "$CLOCK"; }
alive() { test "$(clock)" -lt 75 || test "$CASE" != ready; }
sleep() {
    test "$1" = 0.05 || exit 91
    n=$(clock); step=50; test "$CASE" != boundary || step=25; echo "$((n+step))" >"$CLOCK"
    if test "$CASE" = cancel; then kill -TERM $$; fi
}
trap 'exit 74' TERM
end=125
${loop}
`;
        const result = spawnSync('/bin/sh', ['-c', script], {
            env: { ...process.env, CLOCK: clock, CASE: scenario },
            timeout: 2000,
        });
        assert.equal(result.status, scenario === 'ready' ? 0 : 74, result.stderr.toString());
        assert.equal(
            Number(readFileSync(clock, 'utf8')),
            scenario === 'ready'
                ? 100
                : scenario === 'deadline'
                  ? 150
                  : scenario === 'boundary'
                    ? 125
                    : 50
        );
    }
});

test('production monotonic clock reads decimal hundredths without shell octal interpretation', () => {
    const directory = mkdtempSync(join(temp, 'uptime-clock-'));
    const uptime = join(directory, 'uptime');
    const clock = template.slice(template.indexOf('clock() {'), template.indexOf('\nbegan='));
    for (const fraction of ['00', '08', '09', '90']) {
        writeFileSync(uptime, `123.${fraction} 0.00\n`);
        const result = spawnSync(
            '/bin/sh',
            ['-c', clock.replace('/proc/uptime', uptime) + '\nclock'],
            {
                timeout: 2000,
            }
        );
        assert.equal(result.status, 0, result.stderr.toString());
        assert.equal(Number(result.stdout.toString()), 123000 + Number(fraction) * 10);
    }
});


test('capture budgets admit measured OEM traversal and retain finite nested cancellation bounds', () => {
    const java = readFileSync(new URL('observation/src/ru/voboost/installer/observation/Main.java', project), 'utf8');
    const operations = readFileSync(new URL('src-tauri/src/commands/operations.rs', project), 'utf8');
    const capture = Number(java.match(/CAPTURE_BUDGET_MS = (\d+);/)?.[1]);
    const grace = Number(java.match(/HALT_GRACE_MS = (\d+);/)?.[1]);
    const shell = Number(template.match(/end=\$\(\(start\+(\d+)\)\)/)?.[1]);
    const transport = Number(operations.match(/Self::EmulatorCheck\(_\) \| Self::EmulatorLegacySnapshot => Duration::from_secs\((\d+)\)/)?.[1]) * 1000;
    // The retained 126/128 captures exhausted 15s while making progress.
    assert.ok(capture >= 24000 && capture <= 30000);
    assert.ok(grace >= 1000 && grace <= 5000);
    assert.ok(shell >= capture + grace + 2000 && shell <= 40000);
    // Reserve bounded startup, native diagnostics and cleanup inside the host deadline.
    assert.ok(transport >= shell + 15000 && transport <= 180000);
    assert.match(java, /deadline = SystemClock.uptimeMillis\(\) \+ CAPTURE_BUDGET_MS;/);
    assert.match(java, /Thread.sleep\(CAPTURE_BUDGET_MS\)/);
    assert.match(java, /Thread.sleep\(CAPTURE_BUDGET_MS \+ HALT_GRACE_MS\)/);
    assert.match(template, /trap 'exit 74' HUP INT TERM/);
});


test('production helper loop admits a progressing 26s capture but expires a stuck helper', () => {
    const loop = template.slice(template.indexOf('end=$((start+'), template.indexOf('run_end='));
    const directory = mkdtempSync(join(temp, 'budget-clock-'));
    const clock = join(directory, 'clock');
    for (const progressing of [true, false]) {
        writeFileSync(clock, '0');
        const script = `
clock() { /bin/cat "$CLOCK"; }
alive() { test "$PROGRESSING" != true || test "$(clock)" -lt 26000; }
sleep() { test "$1" = 0.05 || exit 91; n=$(clock); echo "$((n+1000))" >"$CLOCK"; }
start=0
${loop}
`;
        const run = (source: string) => spawnSync('/bin/sh', ['-c', source], {
            env: { ...process.env, CLOCK: clock, PROGRESSING: String(progressing) }, timeout: 3000,
        });
        const result = run(script);
        assert.equal(result.status, progressing ? 0 : 74, result.stderr.toString());
        assert.equal(Number(readFileSync(clock, 'utf8')), progressing ? 26000 : 37000);
        if (progressing) {
            writeFileSync(clock, '0');
            assert.equal(run(script.replace('start+37000', 'start+22000')).status, 74);
        }
    }
});
