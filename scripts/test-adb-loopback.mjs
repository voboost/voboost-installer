#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const source = join(root, 'src-tauri/adb');
const names = [
    'abi-selection',
    'shell-stream',
    'upload-eof',
    'cancel-isolation',
    'input-cancel-wakes',
    'input-eof-wakes',
    'auth-signature',
    'auth-unauthorized',
    'missing-shell-v2',
    'malformed-magic',
    'malformed-size',
    'malformed-checksum',
    'truncated-header',
    'truncated-payload',
    'stls',
    'reconnect-generation',
    'shutdown-idle',
    'shutdown-partial',
    'shutdown-write',
    'legacy-checksum',
    'control-services',
    'packet-deadline',
    'transport-close-io',
    'usb-kick-inflight',
    'usb-close-unstarted',
    'transport-write-deadline',
    'packet-eintr-deadline',
    'device-event-budget',
    'malformed-ack-leak',
    'packet-backlog-bound',
    'socket-backlog-bound',
    'event-replacement-admission',
    'shutdown-device-retry',
    'control-overflow-terminal',
];
const args = process.argv.slice(2);
if (args.length !== 0 && (args.length !== 2 || args[0] !== '--case' || !names.includes(args[1]))) {
    throw new Error(`Usage: node scripts/test-adb-loopback.mjs [--case ${names.join('|')}]`);
}
if (process.platform !== 'darwin' || !['arm64', 'x64'].includes(process.arch)) {
    throw new Error('The native ADB loopback host tests require macOS arm64 or x64');
}
if (Number(process.versions.node.split('.')[0]) !== 24) throw new Error('Node 24 is required');
const selected = args.length === 0 ? names : [args[1]];
const base = join(root, 'build/unified-adb-host-tests');
mkdirSync(base, { recursive: true });
const output = mkdtempSync(join(base, 'run-'));
const temporary = join(output, 'temporary');
mkdirSync(temporary);
const environment = {
    ...process.env,
    TMPDIR: temporary,
    ZERO_AR_DATE: '1',
    MACOSX_DEPLOYMENT_TARGET: '11.0',
};
delete environment.CPATH;
delete environment.CPLUS_INCLUDE_PATH;
let buildLog = '';
let caseLog = '';
const report = {
    environment: 'macOS host; owned loopback peers; simulated IOKit; native_usb=0',
    architecture: process.arch,
    node: process.version,
    cases: [],
};

function command(executable, arguments_, timeout = 120000) {
    const result = spawnSync(executable, arguments_, {
        cwd: root,
        env: environment,
        encoding: 'utf8',
        timeout,
        maxBuffer: 16 * 1024 * 1024,
    });
    buildLog += result.stdout ?? '';
    buildLog += result.stderr ?? '';
    if (result.error || result.status !== 0) {
        throw new Error(
            `${executable} failed: ${result.error?.message ?? `exit ${result.status}`}\n${result.stderr ?? ''}`
        );
    }
    return result.stdout.trim();
}

try {
    const compiler = command('xcrun', ['--sdk', 'macosx', '--find', 'clang++']);
    const sdk = command('xcrun', ['--sdk', 'macosx', '--show-sdk-path']);
    report.compiler = compiler;
    report.sdk = sdk;
    const includes = [
        'compat',
        'overlay',
        'upstream/adb',
        'upstream/adb/fdevent',
        'upstream/base/include',
        'upstream/base',
        'upstream/cutils/libcutils/include',
        'upstream/log/liblog/include',
        '.',
    ];
    const flags = [
        '-arch',
        process.arch === 'arm64' ? 'arm64' : 'x86_64',
        '-isysroot',
        sdk,
        '-mmacosx-version-min=11.0',
        '-std=c++20',
        '-Oz',
        '-g0',
        '-fvisibility=hidden',
        '-fno-ident',
        `-ffile-prefix-map=${source}=`,
        '-DADB_HOST=1',
        '-DADB_VERSION=41',
        '-D_FILE_OFFSET_BITS=64',
        '-D_GNU_SOURCE',
        '-Wno-deprecated-declarations',
        '-Wno-deprecated-anon-enum-enum-conversion',
        '-Wno-unused-result',
        ...includes.map((name) => `-I${join(source, name)}`),
    ];
    const manifest = JSON.parse(readFileSync(join(source, 'sources.json'), 'utf8'));
    if (manifest.schema !== 1 || !Array.isArray(manifest.files))
        throw new Error('Unsupported native ADB source manifest');
    const sources = manifest.files
        .map((entry) => entry.path)
        .filter((path) => path.endsWith('.cpp'));
    if (
        sources.length === 0 ||
        sources.some(
            (path) =>
                path.startsWith('/') ||
                path.split('/').some((part) => part === '..' || part === 'tests')
        )
    )
        throw new Error('Unsafe production source inventory');
    const objects = sources.map((path, index) => {
        const object = join(temporary, `production-${index}.o`);
        const input = path === 'host_api.cpp' ? 'tests/host_api.cpp' : path;
        command(compiler, [...flags, '-c', join(source, input), '-o', object]);
        return object;
    });
    const archive = join(temporary, 'libvoboost_adb_host.a');
    command('xcrun', ['ar', 'rcs', archive, ...objects]);
    const executable = join(temporary, 'loopback');
    command(compiler, [
        ...flags,
        join(source, 'tests/loopback.cpp'),
        join(source, 'tests/usb_osx.cpp'),
        archive,
        '-Wl,-dead_strip',
        '-Wl,-U,_vab_host_attach_emulator',
        '-framework',
        'CoreFoundation',
        '-framework',
        'IOKit',
        '-framework',
        'Security',
        '-o',
        executable,
    ]);
    for (const name of selected) {
        const fixture = join(temporary, `fixture-${name}`);
        mkdirSync(fixture);
        const result = spawnSync(executable, [name, fixture], {
            cwd: root,
            env: environment,
            encoding: 'utf8',
            timeout: 20000,
            maxBuffer: 1024 * 1024,
        });
        const text = `${result.stdout ?? ''}${result.stderr ?? ''}`;
        process.stdout.write(text);
        caseLog += text;
        if (result.status !== 0 && !text.includes(`FAIL ${name}:`)) {
            const failure = `FAIL ${name}: ${result.error?.message ?? (result.signal ? `terminated ${result.signal}` : `exit ${result.status}`)}\n`;
            process.stdout.write(failure);
            caseLog += failure;
        }
        report.cases.push({
            name,
            status: result.status,
            signal: result.signal,
            error: result.error?.message ?? null,
        });
    }
    if (report.cases.some((entry) => entry.status !== 0)) process.exitCode = 1;
} catch (error) {
    report.error = error.message;
    console.error(error.message);
    process.exitCode = 1;
} finally {
    writeFileSync(join(output, 'build.log'), buildLog);
    writeFileSync(join(output, 'cases.log'), caseLog);
    writeFileSync(join(output, 'report.json'), `${JSON.stringify(report, null, 2)}\n`);
    if (existsSync(temporary)) rmSync(temporary, { recursive: true });
    console.log(`Evidence: ${output}`);
}
