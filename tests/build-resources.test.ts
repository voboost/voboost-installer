import fs from 'node:fs';
import crypto from 'node:crypto';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { prepareBuildResources } from '../src/build/build-resources.ts';
import { ADB_RESOURCE_MANIFEST } from '../src/build/lib-resources.ts';

const temporaryDirectories: string[] = [];

function createFixture(): { resourcesDir: string; stagedDir: string } {
    const projectDir = fs.mkdtempSync(path.join(os.tmpdir(), 'voboost-resources-test-'));
    temporaryDirectories.push(projectDir);
    const resourcesDir = path.join(projectDir, 'src-tauri/resources/adb');
    const stagedDir = path.join(projectDir, 'src-tauri/resources-staged');
    fs.mkdirSync(resourcesDir, { recursive: true });
    return { resourcesDir, stagedDir };
}

afterEach(() => {
    for (const directory of temporaryDirectories.splice(0)) {
        fs.rmSync(directory, { recursive: true, force: true });
    }
});

describe('resource staging', () => {
    it('serializes test files that share the generated Rust resource directory', () => {
        const config = fs.readFileSync(path.resolve('config/vite.config.ts'), 'utf8');
        expect(config).toContain('fileParallelism: false');
    });

    it.each(['arm64', 'x86_64'])('stages no external ADB for native macOS %s', (architecture) => {
        const fixture = createFixture();
        const runCommand = vi.fn();
        const staged = prepareBuildResources({
            ...fixture,
            platform: 'darwin',
            architecture,
            runCommand,
        });
        expect(staged).toEqual([]);
        expect(runCommand).not.toHaveBeenCalled();
        expect(fs.readdirSync(fixture.stagedDir)).toEqual([ADB_RESOURCE_MANIFEST]);
        expect(fs.readFileSync(path.join(fixture.stagedDir, ADB_RESOURCE_MANIFEST), 'utf8')).toBe(
            'voboost-adb-resources-v1\nplatform\tdarwin\n'
        );
    });

    it('stages the complete Windows ADB set', () => {
        const fixture = createFixture();
        const windowsDir = path.join(fixture.resourcesDir, 'win');
        fs.mkdirSync(windowsDir);
        fs.mkdirSync(path.join(fixture.stagedDir, 'win'), { recursive: true });
        fs.writeFileSync(path.join(fixture.stagedDir, 'win/untrusted.dll'), 'attacker');
        for (const file of ['adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll']) {
            fs.writeFileSync(path.join(windowsDir, file), file);
        }

        const staged = prepareBuildResources({ ...fixture, platform: 'win32' });

        expect(staged.map((entry) => path.basename(entry))).toEqual([
            'adb.exe',
            'AdbWinApi.dll',
            'AdbWinUsbApi.dll',
        ]);
        const manifest = fs.readFileSync(
            path.join(fixture.stagedDir, ADB_RESOURCE_MANIFEST),
            'utf8'
        );
        for (const fileName of ['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe']) {
            expect(manifest).toContain(
                `win/${fileName}\t${Buffer.byteLength(fileName)}\t${crypto
                    .createHash('sha256')
                    .update(fileName)
                    .digest('hex')}`
            );
        }
        expect(fs.readdirSync(path.join(fixture.stagedDir, 'win')).sort()).toEqual([
            'AdbWinApi.dll',
            'AdbWinUsbApi.dll',
            'adb.exe',
        ]);
    });

    it('creates an empty staging directory for Linux', () => {
        const fixture = createFixture();

        expect(prepareBuildResources({ ...fixture, platform: 'linux' })).toEqual([]);
        expect(fs.readdirSync(fixture.stagedDir)).toEqual([ADB_RESOURCE_MANIFEST]);
        expect(fs.readFileSync(path.join(fixture.stagedDir, ADB_RESOURCE_MANIFEST), 'utf8')).toBe(
            'voboost-adb-resources-v1\nplatform\tlinux\n'
        );
    });

    it('rejects unsupported platforms instead of treating them as Windows', () => {
        const fixture = createFixture();

        expect(() => prepareBuildResources({ ...fixture, platform: 'freebsd' })).toThrow(
            'Unsupported build platform: freebsd'
        );
    });

    it('rejects a staging target outside the generated resources directory', () => {
        const fixture = createFixture();

        expect(() =>
            prepareBuildResources({
                ...fixture,
                platform: 'linux',
                stagedDir: path.dirname(fixture.stagedDir),
            })
        ).toThrow(/Unsafe staging directory/);
    });
});
