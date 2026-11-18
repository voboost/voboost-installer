import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { prepareObservation } from '../src/build/observation-helper.ts';

const repositoryRoot = path.resolve(import.meta.dirname, '..');
const observationInput = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-helper-input-'));
beforeAll(
    () =>
        prepareObservation(
            observationInput,
            process.env.ANDROID_SDK_ROOT ?? '',
            process.env.JAVA_HOME ?? ''
        ),
    60000
);
afterAll(() => fs.rmSync(observationInput, { recursive: true, force: true }));

function runHelper(mode: string) {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-helper-'));
    const repo = path.join(root, 'repo');
    const bin = path.join(root, 'bin');
    const temp = path.join(root, 'temp');
    const staged = path.join(repo, 'src-tauri/resources-staged');
    const wire = path.join(repo, 'src-tauri/tests/fixtures/wire');
    const original = Buffer.from([0, 255, 32, 10]);
    for (const dir of [bin, temp, staged, wire, path.join(repo, 'scripts')]) {
        fs.mkdirSync(dir, { recursive: true });
    }
    fs.copyFileSync(
        path.join(repositoryRoot, 'scripts/cargo-test-with-ephemeral-role-roots.sh'),
        path.join(repo, 'scripts/helper.sh')
    );
    fs.copyFileSync(
        path.join(repositoryRoot, 'src-tauri/tests/fixtures/wire/installed-healthy.json'),
        path.join(wire, 'installed-healthy.json')
    );
    fs.writeFileSync(path.join(staged, 'original'), original);
    fs.writeFileSync(
        path.join(bin, 'node'),
        `#!/bin/sh
case "$1" in
    *role-trust-roots.ts) mkdir -p "$3"; printf 'HOST_FIXTURE_ONLY=1\\n' > "$4" ;;
    *observation-helper.ts) mkdir -p "$2"; cp "$FIXTURE_OBSERVATION_INPUT"/helper.jar "$FIXTURE_OBSERVATION_INPUT"/provenance.json "$FIXTURE_OBSERVATION_INPUT"/helper-manifest.txt "$2/" ;;
    *build-test-resources.ts) mkdir -p "$FIXTURE_REPO/src-tauri/resources-staged"; printf generated > "$FIXTURE_REPO/src-tauri/resources-staged/generated" ;;
    *) exec "$FIXTURE_NODE" "$@" ;;
esac
`,
        { mode: 0o755 }
    );
    fs.writeFileSync(
        path.join(bin, 'cargo'),
        `#!/bin/sh
cmp "$FIXTURE_OBSERVATION_INPUT/helper.jar" "$VOBOOST_OBSERVATION_DIRECTORY/helper.jar" || exit 4
printf '%s' "$VOBOOST_PRODUCT_VERSION" > "$FIXTURE_REPO/test-version"
case "$FIXTURE_MODE" in
    normal) exit 0 ;;
    failure) exit 3 ;;
    TERM) kill -TERM "$PPID"; exit 143 ;;
    INT) kill -INT "$PPID"; exit 130 ;;
    HUP) kill -HUP "$PPID"; exit 129 ;;
esac
`,
        { mode: 0o755 }
    );
    try {
        const result = spawnSync('/bin/sh', [path.join(repo, 'scripts/helper.sh')], {
            env: {
                ...process.env,
                PATH: `${bin}:${process.env.PATH}`,
                TMPDIR: temp,
                VOBOOST_PRODUCT_VERSION: '9.9.9-inherited',
                FIXTURE_MODE: mode,
                FIXTURE_REPO: repo,
                FIXTURE_NODE: process.execPath,
                FIXTURE_OBSERVATION_INPUT: observationInput,
            },
            encoding: 'utf8',
            timeout: 10000,
        });
        expect(result.error).toBeUndefined();
        return {
            status: result.status,
            stderr: result.stderr,
            version: fs.readFileSync(path.join(repo, 'test-version'), 'utf8'),
            stagedNames: fs.readdirSync(staged),
            preserved: fs.readFileSync(path.join(staged, 'original')).equals(original),
            leftovers: fs.readdirSync(temp),
        };
    } finally {
        fs.rmSync(root, { recursive: true, force: true });
    }
}

describe('host test helper', () => {
    it('uses the owning wire fixture version instead of inherited release identity', () => {
        const result = runHelper('normal');
        const fixture = JSON.parse(
            fs.readFileSync(
                path.join(repositoryRoot, 'src-tauri/tests/fixtures/wire/installed-healthy.json'),
                'utf8'
            )
        ) as { installedVersion: string };
        expect(result.status, result.stderr).toBe(0);
        expect(result.version).toBe(fixture.installedVersion);
    });

    it('restores original staging and exit status on normal failure and signals', () => {
        for (const [mode, status] of [
            ['normal', 0],
            ['failure', 3],
            ['TERM', 143],
            ['INT', 130],
            ['HUP', 129],
        ] as const) {
            const result = runHelper(mode);
            expect(result.status, `${mode}: ${result.stderr}`).toBe(status);
            expect(result.stagedNames, mode).toEqual(['original']);
            expect(result.preserved, mode).toBe(true);
            expect(result.leftovers, mode).toEqual([]);
        }
    });
});
