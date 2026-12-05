import { spawnSync, execFileSync } from 'node:child_process';
import { SOURCE_FILES } from '../src/build/source-inputs.ts';
import crypto from 'node:crypto';
import {
    MAC_LICENSE_NAMES,
    WINDOWS_LICENSE_NAMES,
    LICENSE_IDENTITIES,
} from '../src/build/readable-licenses.ts';
import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
    buildMacDmg,
    buildLinuxReleaseTarBzip2,
    buildExecutablePackage,
    inspectExecutablePackage,
    inspectSingleEntryTarBzip2,
    stageMacPackage,
    verifyMacPackageRoot,
    verifyProductClosure,
} from '../src/build/offline-package.ts';

import { ProcessExitError } from '../src/build/lib-process.ts';

import { LINUX_LICENSE_NAMES } from '../src/build/readable-licenses.ts';

const temporary: string[] = [];

afterEach(() => {
    for (const directory of temporary.splice(0)) {
        fs.rmSync(directory, { recursive: true, force: true });
    }
});

function fixture(sourceArtifact?: string) {
    const scratch = path.join(import.meta.dirname, '../build');
    fs.mkdirSync(scratch, { recursive: true });
    const root = fs.mkdtempSync(path.join(scratch, 'voboost-offline-package-'));
    temporary.push(root);
    const closure = path.join(root, 'closure');
    fs.mkdirSync(closure);
    const manifest = JSON.parse(
        fs.readFileSync(
            path.join(
                import.meta.dirname,
                '../../voboost/release/fixtures/voboost/valid/minimal.json'
            ),
            'utf8'
        )
    );
    const module = manifest.artifacts.find(
        (artifact: { file: string }) => artifact.file === 'agent-settings.dex'
    );
    for (let index = 0; index < 50; index += 1) {
        manifest.artifacts.push({
            ...module,
            file: `agent-t${String(index).padStart(3, '0')}.dex`,
        });
    }
    if (sourceArtifact) manifest.artifacts.push({ ...module, file: sourceArtifact });
    for (const artifact of manifest.artifacts) {
        const bytes = Buffer.from(`artifact:${artifact.file}`);
        fs.writeFileSync(path.join(closure, artifact.file), bytes);
        artifact.size = bytes.length;
        artifact.sha256 = crypto.createHash('sha256').update(bytes).digest('hex');
    }
    const manifestBytes = Buffer.from(`${JSON.stringify(manifest)}\n`);
    const key = crypto.generateKeyPairSync('ed25519');
    const publicKey = path.join(root, 'product-public.pem');
    fs.writeFileSync(publicKey, key.publicKey.export({ type: 'spki', format: 'pem' }));
    fs.writeFileSync(path.join(closure, 'voboost.json'), manifestBytes);
    fs.writeFileSync(
        path.join(closure, 'voboost.json.sig'),
        crypto.sign(null, manifestBytes, key.privateKey)
    );
    const catalogSignature = path.join(root, 'catalog-role.sig');
    const installSignature = path.join(root, 'install-role.sig');
    const nativeSignature = path.join(root, 'native-role.sig');
    fs.writeFileSync(
        catalogSignature,
        crypto.sign(
            null,
            Buffer.from('voboost-role-trust-fixture-v1:release-catalog\n'),
            key.privateKey
        )
    );
    fs.writeFileSync(installSignature, Buffer.alloc(64, 1));
    fs.writeFileSync(nativeSignature, Buffer.alloc(64, 2));
    const executable = path.join(root, 'voboost-installer');
    const elf = Buffer.alloc(64);
    Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1]).copy(elf);
    elf.writeUInt16LE(3, 16);
    elf.writeUInt16LE(62, 18);
    fs.writeFileSync(executable, elf, { mode: 0o755 });
    return {
        root,
        closure,
        publicKey,
        executable,
        manifest,
        fixtureSigningKey: key.privateKey,
        roleFixtureSignatures: [catalogSignature, installSignature, nativeSignature] as const,
    };
}

function mode(file: string): number {
    return fs.lstatSync(file).mode & 0o777;
}

function preserveTreeModes(source: string, destination: string): void {
    const metadata = fs.lstatSync(source);
    if (!metadata.isSymbolicLink()) fs.chmodSync(destination, metadata.mode & 0o777);
    if (!metadata.isDirectory()) return;
    for (const name of fs.readdirSync(source)) {
        preserveTreeModes(path.join(source, name), path.join(destination, name));
    }
}

describe('offline executable and macOS package layout', () => {
    it('appends one exact flat signed product closure and rejects tampering', () => {
        const value = fixture();
        const output = path.join(value.root, 'voboost-installer-packed');
        buildExecutablePackage({
            target: 'linux',
            executable: value.executable,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output,
        });
        const table = inspectExecutablePackage(output);
        expect(table.entries.map((entry) => entry.name)).toEqual(
            fs.readdirSync(value.closure).sort()
        );
        expect(table.entries.every((entry) => entry.compression === 'none')).toBe(true);

        const bytes = fs.readFileSync(output);
        bytes[table.entries[0].offset] ^= 1;
        fs.writeFileSync(output, bytes);
        expect(() => inspectExecutablePackage(output)).toThrow(/entry differs/u);
    });

    it('includes only the exact Windows ADB trio in the same portable executable', () => {
        const value = fixture();
        const adb = path.join(value.root, 'adb');
        fs.mkdirSync(adb);
        for (const name of ['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe']) {
            fs.writeFileSync(path.join(adb, name), `runtime:${name}`);
        }
        const output = path.join(value.root, 'voboost-installer.exe');
        buildExecutablePackage({
            target: 'windows',
            executable: value.executable,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output,
            windowsAdbDirectory: adb,
        });
        const names = inspectExecutablePackage(output).entries.map((entry) => entry.name);
        expect(
            names.filter((name) => /^(?:AdbWinApi\.dll|AdbWinUsbApi\.dll|adb\.exe)$/u.test(name))
        ).toEqual(['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe']);
        expect(names).toContain('ADB-LICENSE.txt');
        expect(names).toEqual(
            [
                ...fs.readdirSync(value.closure),
                'ADB-LICENSE.txt',
                'AdbWinApi.dll',
                'AdbWinUsbApi.dll',
                'adb.exe',
                ...WINDOWS_LICENSE_NAMES,
            ].sort()
        );
        const entries = inspectExecutablePackage(output).entries;
        for (const name of WINDOWS_LICENSE_NAMES) {
            expect(entries.find((entry) => entry.name === name)?.sha256).toBe(
                LICENSE_IDENTITIES[name as keyof typeof LICENSE_IDENTITIES]
            );
        }
    });

    it('writes an exact Linux tar.bz2 with readable licenses and unchanged executable closure', () => {
        const value = fixture();
        const executable = path.join(value.root, 'voboost-installer-packed');
        buildExecutablePackage({
            target: 'linux',
            executable: value.executable,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output: executable,
        });
        const archivePath = path.join(value.root, 'voboost-installer-1.0.0-beta1.tar.bz2');
        const run = vi.fn((_command: string, args: readonly string[]) => ({
            status: 0,
            stdout:
                args[0] === '--verify-package'
                    ? '1.0.0-beta1: exact offline closure verified\n'
                    : 'Voboost Installer --install --status --mode MODE --restore --logs DIRECTORY --uninstall --verify-package\n',
            stderr: '',
        }));
        expect(buildLinuxReleaseTarBzip2(executable, archivePath, run)).toBe(archivePath);
        const archive = inspectSingleEntryTarBzip2(archivePath);
        expect(archive.name).toBe('voboost-installer');
        expect(archive.mode).toBe(0o100755);
        expect(archive.data).toEqual(fs.readFileSync(executable));
        expect(fs.statSync(archivePath).size).toBeGreaterThan(0);
        expect(run).toHaveBeenCalledWith(executable, ['--verify-package']);
        expect(run).toHaveBeenCalledWith(executable, ['--help']);

        const repeatedDirectory = path.join(value.root, 'repeated');
        fs.mkdirSync(repeatedDirectory);
        const repeated = path.join(repeatedDirectory, 'voboost-installer-1.0.0-beta1.tar.bz2');
        buildLinuxReleaseTarBzip2(executable, repeated, run);
        expect(fs.readFileSync(repeated)).toEqual(fs.readFileSync(archivePath));

        const decoded = spawnSync('bzip2', ['-dc', '--', archivePath], {
            maxBuffer: 32 * 1024 * 1024,
        });
        expect(decoded.status).toBe(0);
        const unpacked = decoded.stdout;
        const entries: {
            offset: number;
            size: number;
            end: number;
            name: string;
        }[] = [];
        for (let offset = 0; offset < unpacked.length && unpacked[offset] !== 0;) {
            const size = Number.parseInt(
                unpacked.subarray(offset + 124, offset + 135).toString(),
                8
            );
            const end = offset + 512 + Math.ceil(size / 512) * 512;
            entries.push({
                offset,
                size,
                end,
                name: unpacked
                    .subarray(offset, offset + 100)
                    .toString()
                    .split('\0')[0],
            });
            offset = end;
        }
        expect(entries.map((entry) => entry.name)).toEqual([
            'voboost-installer',
            ...LINUX_LICENSE_NAMES,
        ]);
        function rejectMutation(name: string, mutated: Buffer) {
            const file = path.join(value.root, `${name}.tar.bz2`);
            const compressed = spawnSync('bzip2', ['-c'], { input: mutated }).stdout;
            fs.writeFileSync(file, compressed);
            expect(() => inspectSingleEntryTarBzip2(file)).toThrow(/contract|identity|truncated/u);
        }
        const license = entries[1];
        const identity = Buffer.from(unpacked);
        identity[license.offset + 512] ^= 1;
        rejectMutation('changed-license', identity);
        rejectMutation(
            'missing-license',
            Buffer.concat([unpacked.subarray(0, license.offset), unpacked.subarray(license.end)])
        );
        rejectMutation(
            'duplicate-license',
            Buffer.concat([
                unpacked.subarray(0, license.end),
                unpacked.subarray(license.offset, license.end),
                unpacked.subarray(license.end),
            ])
        );
        rejectMutation('extra-trailer', Buffer.concat([unpacked, Buffer.alloc(512)]));
        rejectMutation('truncated-trailer', unpacked.subarray(0, unpacked.length - 1));
        const padding = Buffer.from(unpacked);
        padding[license.offset + 512 + license.size] = 1;
        rejectMutation('nonzero-padding', padding);
        const foreign = Buffer.from(unpacked);
        foreign[license.offset] = 0x58;
        rejectMutation('foreign-entry', foreign);

        const corrupted = path.join(value.root, 'corrupted.tar.bz2');
        const corruptedBytes = fs.readFileSync(archivePath);
        corruptedBytes[Math.floor(corruptedBytes.length / 2)] ^= 1;
        fs.writeFileSync(corrupted, corruptedBytes);
        expect(() => inspectSingleEntryTarBzip2(corrupted)).toThrow(/decompression|contract/u);
    });

    it('rejects raw or incapable Linux executables before creating a tar.bz2', () => {
        const value = fixture();
        const output = path.join(value.root, 'voboost-installer-1.0.0-beta1.tar.bz2');
        expect(() =>
            buildLinuxReleaseTarBzip2(value.executable, output, () => ({
                status: 0,
                stdout: '',
                stderr: '',
            }))
        ).toThrow(/magic/u);
        expect(fs.existsSync(output)).toBe(false);

        const packaged = path.join(value.root, 'packaged');
        buildExecutablePackage({
            target: 'linux',
            executable: value.executable,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output: packaged,
        });
        expect(() =>
            buildLinuxReleaseTarBzip2(packaged, output, (_command, args) => ({
                status: 0,
                stdout:
                    args[0] === '--verify-package'
                        ? '1.0.0-beta1: exact offline closure verified\n'
                        : 'verification-only\n',
                stderr: '',
            }))
        ).toThrow(/lacks capability/u);
        expect(fs.existsSync(output)).toBe(false);
    });

    it('rejects wrong or missing target-specific executable overlays', () => {
        const value = fixture();
        const adb = path.join(value.root, 'adb');
        fs.mkdirSync(adb);
        for (const name of ['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe']) {
            fs.writeFileSync(path.join(adb, name), `runtime:${name}`);
        }
        expect(() =>
            buildExecutablePackage({
                target: 'windows',
                executable: value.executable,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                output: path.join(value.root, 'missing-runtime.exe'),
            })
        ).toThrow(/requires the exact ADB runtime/u);
        expect(() =>
            buildExecutablePackage({
                target: 'linux',
                executable: value.executable,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                output: path.join(value.root, 'wrong-overlay'),
                windowsAdbDirectory: adb,
            })
        ).toThrow(/forbids a Windows ADB runtime/u);
        fs.writeFileSync(path.join(adb, 'foreign.dll'), 'foreign');
        expect(() =>
            buildExecutablePackage({
                target: 'windows',
                executable: value.executable,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                output: path.join(value.root, 'extra-runtime.exe'),
                windowsAdbDirectory: adb,
            })
        ).toThrow(/exact fixed trio/u);
    });

    it.each(['arm64', 'x86_64'] as const)(
        'stages only %s without changing the universal input',
        (architecture) => {
            const value = fixture();
            const application = path.join(value.root, 'input.app');
            const executable = path.join(application, 'Contents/MacOS/voboost-installer');
            fs.mkdirSync(path.dirname(executable), { recursive: true });
            fs.writeFileSync(executable, 'universal-input', { mode: 0o755 });
            fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
            const output = path.join(value.root, 'thin-root');
            const run = vi.fn((_command: string, args: readonly string[]) => {
                if (args[1] === '-thin') {
                    fs.writeFileSync(args[4], architecture, { mode: 0o755 });
                    return { status: 0, stdout: '', stderr: '' };
                }
                return {
                    status: 0,
                    stdout: args[1] === executable ? 'x86_64 arm64\n' : `${architecture}\n`,
                    stderr: '',
                };
            });
            stageMacPackage({
                application,
                architecture,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                output,
                runCommand: run,
            });
            expect(fs.readFileSync(executable, 'utf8')).toBe('universal-input');
            expect(
                fs.readFileSync(
                    path.join(output, 'Voboost Installer.app/Contents/MacOS/voboost-installer'),
                    'utf8'
                )
            ).toBe(architecture);
            expect(
                fs.existsSync(path.join(output, 'Voboost Installer.app/Contents/Resources/adb'))
            ).toBe(false);
        }
    );

    it('stages the exact universal macOS app, root CLI symlink, and flat closure without external ADB once', () => {
        const value = fixture();
        const application = path.join(value.root, 'input.app');
        const executable = path.join(application, 'Contents/MacOS/voboost-installer');
        fs.mkdirSync(path.dirname(executable), { recursive: true });
        fs.writeFileSync(executable, 'Mach-O-universal', { mode: 0o755 });
        fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
        const output = path.join(value.root, 'dmg-root');
        const run = vi.fn(() => ({
            status: 0,
            stdout: 'x86_64 arm64\n',
            stderr: '',
        }));
        const previousUmask = process.umask(0o077);
        try {
            stageMacPackage({
                application,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                output,
                runCommand: run,
            });
        } finally {
            process.umask(previousUmask);
        }
        expect(run).toHaveBeenNthCalledWith(1, 'lipo', ['-archs', executable]);
        expect(run).toHaveBeenCalledTimes(2);
        expect(fs.readlinkSync(path.join(output, 'voboost-installer'))).toBe(
            'Voboost Installer.app/Contents/MacOS/voboost-installer'
        );
        expect(fs.readdirSync(output).sort()).toEqual([
            'Voboost Installer.app',
            'voboost-installer',
        ]);
        const resources = path.join(output, 'Voboost Installer.app/Contents/Resources');
        expect(fs.readFileSync(path.join(resources, 'icon.icns'))).toEqual(
            fs.readFileSync(path.join(import.meta.dirname, '../src-tauri/icons/icon.icns'))
        );
        expect(fs.readdirSync(resources).sort()).toEqual(
            [...MAC_LICENSE_NAMES, 'icon.icns', ...fs.readdirSync(value.closure)].sort()
        );
        expect(
            verifyProductClosure(resources, value.publicKey, [...MAC_LICENSE_NAMES, 'icon.icns'])
                .releaseIdentity
        ).toBe('1.0.0-beta1');
        for (const directory of [
            output,
            path.join(output, 'Voboost Installer.app'),
            path.join(output, 'Voboost Installer.app/Contents'),
            path.join(output, 'Voboost Installer.app/Contents/MacOS'),
            resources,
        ]) {
            expect(fs.lstatSync(directory).isDirectory()).toBe(true);
            expect(mode(directory)).toBe(0o755);
        }
        for (const file of [
            path.join(output, 'Voboost Installer.app/Contents/MacOS/voboost-installer'),
        ]) {
            expect(fs.lstatSync(file).isFile()).toBe(true);
            expect(mode(file)).toBe(0o755);
        }
        for (const file of [
            path.join(output, 'Voboost Installer.app/Contents/Info.plist'),
            ...fs.readdirSync(value.closure).map((name) => path.join(resources, name)),
        ]) {
            expect(fs.lstatSync(file).isFile()).toBe(true);
            expect(mode(file)).toBe(0o644);
        }
        expect(fs.lstatSync(path.join(output, 'voboost-installer')).isSymbolicLink()).toBe(true);
    });

    it('rejects source delivery files in macOS application and signed-closure inputs', () => {
        for (const name of SOURCE_FILES) {
            for (const location of ['application', 'closure']) {
                const value = fixture(location === 'closure' ? name : undefined);
                const application = path.join(value.root, 'source-input.app');
                const executable = path.join(application, 'Contents/MacOS/voboost-installer');
                fs.mkdirSync(path.dirname(executable), { recursive: true });
                fs.writeFileSync(executable, 'Mach-O-universal', { mode: 0o755 });
                fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
                if (location === 'application') {
                    fs.writeFileSync(
                        path.join(application, 'Contents', name),
                        'forbidden source payload'
                    );
                }
                const output = path.join(value.root, 'source-free-staging');

                expect(() =>
                    stageMacPackage({
                        application,
                        closure: value.closure,
                        manifestPublicKey: value.publicKey,
                        output,
                        runCommand: () => ({
                            status: 0,
                            stdout: 'x86_64 arm64\n',
                            stderr: '',
                        }),
                    })
                ).toThrow(/source payload/u);
                expect(fs.existsSync(output)).toBe(false);
            }
        }
    });

    it.each([
        'normal',
        'output-race',
        'busy-once',
        'busy-exhausted',
        'nonbusy',
        'working-attach-failure',
        'primary-copy-failure',
        'visible-cli-in-hidden-directory',
        'primary-cleanup-busy',
        'readonly-busy',
        'foreign-signed-closure',
        'input-switch-before-verification',
    ] as const)('builds the canonical DMG and safely handles detach: %s', (scenario) => {
        const value = fixture('translation.kzb');
        const application = path.join(value.root, 'input.app');
        const executable = path.join(application, 'Contents/MacOS/voboost-installer');
        fs.mkdirSync(path.dirname(executable), { recursive: true });
        fs.writeFileSync(executable, 'Mach-O-universal', { mode: 0o755 });
        fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
        const output = path.join(
            value.root,
            scenario === 'visible-cli-in-hidden-directory' ? 'hidden' : '',
            'voboost-installer-1.0.0-beta1.dmg'
        );
        let source = '';
        let image = '';
        let writableMount = '';
        let writableAttaches = 0;
        const detaches: string[] = [];
        const copied: string[] = [];
        const primary = new Error('original resource copy failure');
        const warning = vi.spyOn(console, 'error').mockImplementation(() => {});
        const run = vi.fn((command: string, args: readonly string[]) => {
            if (command === 'hdiutil' && args[0] === 'detach') {
                detaches.push(args[1]);
                if (
                    writableAttaches === 2 &&
                    (scenario === 'busy-exhausted' ||
                        scenario === 'primary-cleanup-busy' ||
                        (scenario === 'readonly-busy' && args[1].endsWith('/verify-mount')) ||
                        (scenario === 'busy-once' && detaches.length === 2))
                ) {
                    throw new ProcessExitError('Resource busy', 16);
                }
                if (writableAttaches === 2 && scenario === 'nonbusy') {
                    throw new ProcessExitError('permission denied', 1);
                }
            }
            if (args.includes('--adb-backend'))
                return { status: 0, stdout: 'direct\n', stderr: '' };
            if (command === 'lipo') return { status: 0, stdout: 'x86_64 arm64\n', stderr: '' };
            const cliFlags = scenario === 'visible-cli-in-hidden-directory' ? '-' : 'hidden';
            if (command === 'stat') {
                expect(args.slice(0, -1)).toEqual(['-f', '%Sf']);
                expect(fs.lstatSync(args.at(-1)!).isSymbolicLink()).toBe(true);
                return { status: 0, stdout: cliFlags + '\n', stderr: '' };
            }
            if (args.includes('--verify-package')) {
                return {
                    status: 0,
                    stdout: '1.0.0-beta1: exact offline closure verified\n',
                    stderr: '',
                };
            }
            if (args.includes('--adb-backend'))
                return { status: 0, stdout: 'direct\n', stderr: '' };
            if (args.includes('--dry-run')) {
                const label = args.includes('--install')
                    ? 'Install'
                    : args.includes('--restore')
                      ? 'Restore'
                      : args.includes('--uninstall')
                        ? 'Uninstall'
                        : args.includes('--status')
                          ? 'Status'
                          : args.includes('--mode')
                            ? 'Startup mode'
                            : 'Logs';
                return {
                    status: 0,
                    stdout: `${label} dry-run completed; no ADB binary was resolved and no device operation was performed.\n`,
                    stderr: '',
                };
            }
            if (command === '/usr/libexec/PlistBuddy') {
                const field = args[1].replace('Print :', '');
                return {
                    status: 0,
                    stdout: `${field === 'CFBundleIconFile' ? 'icon.icns' : field === 'CFBundleExecutable' ? 'voboost-installer' : 'Voboost Installer'}\n`,
                    stderr: '',
                };
            }
            if (command === 'codesign' && args[0] === '--force') {
                source = path.dirname(args.at(-1)!);
                const signature = path.join(args.at(-1)!, 'Contents/_CodeSignature');
                fs.mkdirSync(signature);
                fs.writeFileSync(path.join(signature, 'CodeResources'), 'code-signature');
            }
            if (command === 'hdiutil' && args[0] === 'create') {
                image = args.at(-1) as string;
                fs.writeFileSync(image, 'image-fixture');
            }
            if (command === 'hdiutil' && args[0] === 'attach' && !args.includes('-readonly')) {
                writableMount = args[args.indexOf('-mountpoint') + 1];
                const noLog = path.join(writableMount, '.fseventsd/no_log');
                expect(fs.existsSync(noLog)).toBe(writableAttaches === 1);
                if (writableAttaches === 1 && scenario === 'working-attach-failure') {
                    throw primary;
                }
                writableAttaches += 1;
                fs.mkdirSync(writableMount, { recursive: true });
                fs.chmodSync(writableMount, 0o755);
            }
            if (command === 'mkbom') {
                fs.copyFileSync(args.at(-2)!, args.at(-1)!);
            }
            if (command === 'ditto') {
                const [input, destination] = args.slice(-2);
                if (args.includes('--bom')) {
                    expect(fs.readdirSync(input).sort()).toEqual([
                        'Voboost Installer.app',
                        'voboost-installer',
                    ]);
                    const bom = args[args.indexOf('--bom') + 1];
                    for (const directory of fs.readFileSync(bom, 'utf8').trimEnd().split('\n')) {
                        const from = path.join(input, directory);
                        const to = path.join(destination, directory);
                        fs.mkdirSync(to, { recursive: true });
                        fs.chmodSync(to, mode(from));
                    }
                } else {
                    const name = path.basename(input);
                    if (
                        name === 'translation.kzb' &&
                        (scenario === 'primary-cleanup-busy' || scenario === 'primary-copy-failure')
                    ) {
                        throw primary;
                    }
                    copied.push(name);
                    fs.copyFileSync(input, destination);
                    fs.chmodSync(destination, mode(input));
                }
            }
            if (command === 'cp') {
                const [input, destination] = args.slice(-2);
                fs.symlinkSync(fs.readlinkSync(input), destination);
            }
            if (command === 'hdiutil' && args[0] === 'convert') {
                fs.copyFileSync(image, args.at(-1)!);
                if (scenario === 'output-race') fs.writeFileSync(output, 'foreign-output');
            }
            if (command === 'hdiutil' && args[0] === 'attach' && args.includes('-readonly')) {
                for (const name of SOURCE_FILES) {
                    expect(fs.existsSync(path.join(source, name))).toBe(false);
                }
                const mount = args[args.indexOf('-mountpoint') + 1];
                fs.mkdirSync(mount, { recursive: true });
                fs.chmodSync(mount, 0o755);
                expect(fs.readdirSync(writableMount).sort()).toEqual([
                    'Voboost Installer.app',
                    'voboost-installer',
                ]);
                for (const name of fs.readdirSync(writableMount)) {
                    fs.cpSync(path.join(writableMount, name), path.join(mount, name), {
                        recursive: true,
                        dereference: false,
                        verbatimSymlinks: true,
                    });
                    preserveTreeModes(path.join(writableMount, name), path.join(mount, name));
                }
                if (scenario === 'foreign-signed-closure') {
                    const resources = path.join(mount, 'Voboost Installer.app/Contents/Resources');
                    const foreign = { ...value.manifest, alternateFixture: true };
                    const foreignBytes = Buffer.from(`${JSON.stringify(foreign)}\n`);
                    fs.writeFileSync(path.join(resources, 'voboost.json'), foreignBytes);
                    fs.writeFileSync(
                        path.join(resources, 'voboost.json.sig'),
                        crypto.sign(null, foreignBytes, value.fixtureSigningKey)
                    );
                    expect(
                        verifyProductClosure(resources, value.publicKey, [
                            ...MAC_LICENSE_NAMES,
                            'icon.icns',
                        ]).releaseIdentity
                    ).toBe('1.0.0-beta1');
                }
            }
            return { status: 0, stdout: '', stderr: '' };
        });

        const originalRead = fs.readFileSync.bind(fs);
        let switched = false;
        const readSpy =
            scenario === 'input-switch-before-verification'
                ? vi
                      .spyOn(fs, 'readFileSync')
                      .mockImplementation((...args: Parameters<typeof fs.readFileSync>) => {
                          const bytes = originalRead(...args);
                          if (
                              !switched &&
                              args[0] === path.join(value.closure, 'voboost.json.sig')
                          ) {
                              switched = true;
                              const replacement = Buffer.from(
                                  `${JSON.stringify({ ...value.manifest, alternateFixture: true })}\n`
                              );
                              fs.writeFileSync(
                                  path.join(value.closure, 'voboost.json'),
                                  replacement
                              );
                              fs.writeFileSync(
                                  path.join(value.closure, 'voboost.json.sig'),
                                  crypto.sign(null, replacement, value.fixtureSigningKey)
                              );
                          }
                          return bytes;
                      })
                : undefined;
        const previousUmask = process.umask(0o077);
        const build = () =>
            buildMacDmg({
                application,
                closure: value.closure,
                manifestPublicKey: value.publicKey,
                roleFixtureSignatures: value.roleFixtureSignatures,
                output,
                runCommand: run,
            });
        try {
            if (scenario === 'normal' || scenario === 'busy-once') {
                expect(build()).toBe(output);
            } else if (scenario === 'output-race') {
                expect(build).toThrow(/EEXIST/u);
                expect(fs.readFileSync(output, 'utf8')).toBe('foreign-output');
                expect(fs.existsSync(path.dirname(image))).toBe(false);
                return;
            } else if (scenario === 'input-switch-before-verification') {
                expect(build).toThrow(/selected closure changed during verification/u);
                expect(fs.existsSync(output)).toBe(false);
                return;
            } else if (scenario === 'foreign-signed-closure') {
                expect(build).toThrow(/selected closure bytes differ/u);
                expect(detaches).toHaveLength(3);
                expect(fs.existsSync(output)).toBe(false);
                return;
            } else if (scenario === 'visible-cli-in-hidden-directory') {
                expect(build).toThrow(/CLI symlink is not hidden/u);
                expect(detaches).toHaveLength(3);
                expect(fs.existsSync(output)).toBe(false);
                return;
            } else if (
                scenario === 'working-attach-failure' ||
                scenario === 'primary-copy-failure'
            ) {
                expect(build).toThrow(primary);
                expect(detaches).toEqual(
                    scenario === 'working-attach-failure'
                        ? [writableMount]
                        : [writableMount, writableMount]
                );
                expect(fs.existsSync(image)).toBe(false);
                expect(fs.existsSync(output)).toBe(false);
                return;
            } else {
                expect(build).toThrow(
                    scenario === 'primary-cleanup-busy'
                        ? primary
                        : scenario === 'nonbusy'
                          ? 'permission denied'
                          : 'Resource busy'
                );
                expect(detaches).toHaveLength(
                    scenario === 'nonbusy' ? 2 : scenario === 'readonly-busy' ? 6 : 5
                );
                expect(new Set(detaches)).toEqual(
                    new Set([
                        path.join(path.dirname(image), 'mount'),
                        ...(scenario === 'readonly-busy'
                            ? [path.join(path.dirname(image), 'verify-mount')]
                            : []),
                    ])
                );
                expect(fs.existsSync(image)).toBe(true);
                expect(run.mock.calls.some(([, args]) => args[0] === 'convert')).toBe(
                    scenario === 'readonly-busy'
                );
                expect(fs.existsSync(output)).toBe(scenario === 'readonly-busy');
                return;
            }
        } finally {
            process.umask(previousUmask);
            readSpy?.mockRestore();
            warning.mockRestore();
            // This injected runner never mounted a real image.
            if (image && fs.existsSync(path.dirname(image))) temporary.push(path.dirname(image));
        }
        expect(detaches).toHaveLength(scenario === 'busy-once' ? 4 : 3);
        expect(
            detaches.every(
                (mount) =>
                    mount === path.join(path.dirname(image), 'mount') ||
                    mount === path.join(path.dirname(image), 'verify-mount')
            )
        ).toBe(true);
        expect(fs.existsSync(path.dirname(image))).toBe(false);
        expect(fs.readFileSync(output, 'utf8')).toBe('image-fixture');
        const layout = [
            'CodeResources',
            'voboost-installer',
            'dobby-LICENSE.txt',
            'LICENSE',
            'agents.json',
            'voboost.json',
            'translation.kzb',
            'agent-common.dex',
            'voboost-app.apk',
            'libvoboost-runtime-cluster.so',
            'voboost-cluster-daemon',
            'libimplant-arm64-v8a.so',
            'libimplant-armeabi-v7a.so',
            'voboost-daemon',
            'icon.icns',
            'Info.plist',
        ];
        expect(copied.filter((name) => layout.includes(name))).toEqual(layout);
        expect(copied).toHaveLength(MAC_LICENSE_NAMES.length + value.manifest.artifacts.length + 6);
        expect(run.mock.calls.filter(([, args]) => args[0] === 'convert')).toHaveLength(1);
        expect(run).toHaveBeenCalledWith(
            'hdiutil',
            [
                'convert',
                image,
                '-format',
                'ULMO',
                '-imagekey',
                'udif-chunk-size=8192',
                '-o',
                path.join(path.dirname(image), 'compressed.dmg'),
            ],
            { inherit: true }
        );
        expect(run).toHaveBeenCalledWith(
            'hdiutil',
            ['attach', '-readonly', '-nobrowse', '-mountpoint', expect.any(String), output],
            { inherit: true }
        );
        expect(run).toHaveBeenCalledWith('hdiutil', ['detach', expect.any(String)]);
        expect(run).toHaveBeenCalledWith(
            expect.stringMatching(/Voboost Installer\.app\/Contents\/MacOS\/voboost-installer$/u),
            ['--install', '--dry-run']
        );
        expect(run).toHaveBeenCalledWith(
            expect.stringMatching(/Voboost Installer\.app\/Contents\/MacOS\/voboost-installer$/u),
            ['--verify-package']
        );
        expect(run).toHaveBeenCalledWith(expect.stringMatching(/\/voboost-installer$/u), [
            '--verify-package',
        ]);
        expect(run).toHaveBeenCalledWith(expect.stringMatching(/\/voboost-installer$/u), [
            '--restore',
            '--dry-run',
        ]);
        const dryRunCalls = run.mock.calls.filter(([, args]) => args.includes('--dry-run'));
        expect(dryRunCalls).toHaveLength(21);
        expect(run.mock.calls.filter(([, args]) => args.includes('--verify-package'))).toHaveLength(
            6
        );
        for (const operation of [
            '--install',
            '--restore',
            '--uninstall',
            '--status',
            '--mode',
            '--logs',
        ]) {
            expect(dryRunCalls.some(([, args]) => args.includes(operation))).toBe(true);
        }
    });

    it('rejects source payloads, altered assets, and nondistributable modes from the remounted macOS image', () => {
        const value = fixture();
        const application = path.join(value.root, 'mode-input.app');
        const executable = path.join(application, 'Contents/MacOS/voboost-installer');
        fs.mkdirSync(path.dirname(executable), { recursive: true });
        fs.writeFileSync(executable, 'Mach-O-universal', { mode: 0o755 });
        fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
        const root = path.join(value.root, 'mounted-image');
        stageMacPackage({
            application,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output: root,
            runCommand: () => ({ status: 0, stdout: 'x86_64 arm64\n', stderr: '' }),
        });
        const signature = path.join(root, 'Voboost Installer.app/Contents/_CodeSignature');
        fs.mkdirSync(signature, { mode: 0o755 });
        fs.writeFileSync(path.join(signature, 'CodeResources'), 'code-signature', {
            mode: 0o644,
        });
        fs.chmodSync(signature, 0o755);
        fs.chmodSync(path.join(signature, 'CodeResources'), 0o644);
        const run = vi.fn((command: string, args: readonly string[]) => {
            if (args.includes('--adb-backend'))
                return { status: 0, stdout: 'direct\n', stderr: '' };
            if (command === 'lipo') return { status: 0, stdout: 'x86_64 arm64\n', stderr: '' };
            if (command === 'ls') return { status: 0, stdout: 'hidden\n', stderr: '' };
            if (command === '/usr/libexec/PlistBuddy') {
                return {
                    status: 0,
                    stdout: `${args[1].includes('CFBundleIconFile') ? 'icon.icns' : args[1].includes('CFBundleExecutable') ? 'voboost-installer' : 'Voboost Installer'}\n`,
                    stderr: '',
                };
            }
            if (args.includes('--verify-package')) {
                return {
                    status: 0,
                    stdout: '1.0.0-beta1: exact offline closure verified\n',
                    stderr: '',
                };
            }
            if (args.includes('--adb-backend'))
                return { status: 0, stdout: 'direct\n', stderr: '' };
            if (args.includes('--dry-run')) {
                const label = args.includes('--install')
                    ? 'Install'
                    : args.includes('--restore')
                      ? 'Restore'
                      : args.includes('--uninstall')
                        ? 'Uninstall'
                        : args.includes('--status')
                          ? 'Status'
                          : args.includes('--mode')
                            ? 'Startup mode'
                            : 'Logs';
                return {
                    status: 0,
                    stdout: `${label} dry-run completed; no ADB binary was resolved and no device operation was performed.\n`,
                    stderr: '',
                };
            }
            return { status: 0, stdout: '', stderr: '' };
        });
        const verify = () =>
            verifyMacPackageRoot({
                root,
                manifestPublicKey: value.publicKey,
                roleFixtureSignatures: value.roleFixtureSignatures,
                run,
            });

        expect(verify).not.toThrow();
        for (const backend of [
            { status: 0, stdout: 'external-cli\n', stderr: '' },
            { status: 0, stdout: 'direct\n', stderr: 'unexpected' },
            { status: 1, stdout: 'direct\n', stderr: '' },
        ]) {
            expect(() =>
                verifyMacPackageRoot({
                    root,
                    manifestPublicKey: value.publicKey,
                    roleFixtureSignatures: value.roleFixtureSignatures,
                    run: (command, args) =>
                        args.includes('--adb-backend') ? backend : run(command, args),
                })
            ).toThrow(/direct IOKit ADB backend/u);
        }
        for (const directory of [
            root,
            path.join(root, 'Voboost Installer.app'),
            path.join(root, 'Voboost Installer.app/Contents'),
            path.join(root, 'Voboost Installer.app/Contents/MacOS'),
            path.join(root, 'Voboost Installer.app/Contents/Resources'),
            signature,
        ]) {
            for (const name of SOURCE_FILES) {
                const file = path.join(directory, name);
                fs.writeFileSync(file, 'forbidden source payload');
                expect(verify).toThrow(/source payload/u);
                fs.unlinkSync(file);
            }
        }
        expect(verify).not.toThrow();
        for (const name of ['adb', 'ADB-LICENSE.txt']) {
            const file = path.join(root, 'Voboost Installer.app/Contents/Resources', name);
            fs.writeFileSync(file, 'forbidden external ADB');
            expect(verify).toThrow();
            fs.unlinkSync(file);
        }
        const icon = path.join(root, 'Voboost Installer.app/Contents/Resources/icon.icns');
        const originalIcon = fs.readFileSync(icon);
        fs.writeFileSync(icon, 'corrupt');
        expect(verify).toThrow(/icon differs/u);
        fs.unlinkSync(icon);
        expect(verify).toThrow();
        fs.symlinkSync(path.join(import.meta.dirname, '../src-tauri/icons/icon.icns'), icon);
        expect(verify).toThrow();
        fs.unlinkSync(icon);
        fs.writeFileSync(icon, originalIcon, { mode: 0o644 });
        fs.chmodSync(icon, 0o600);
        expect(verify).toThrow(/mode differs/u);
        fs.chmodSync(icon, 0o644);
        expect(() =>
            verifyMacPackageRoot({
                root,
                manifestPublicKey: value.publicKey,
                roleFixtureSignatures: value.roleFixtureSignatures,
                run: (command, args) =>
                    command === '/usr/libexec/PlistBuddy' && args[1].includes('CFBundleIconFile')
                        ? { status: 0, stdout: 'missing.icns\n', stderr: '' }
                        : run(command, args),
            })
        ).toThrow(/CFBundleIconFile/u);
        expect(verify).not.toThrow();
        for (const name of MAC_LICENSE_NAMES) {
            const file = path.join(root, 'Voboost Installer.app/Contents/Resources', name);
            const original = fs.readFileSync(file);
            fs.writeFileSync(file, Buffer.concat([original, Buffer.from('changed')]));
            expect(verify).toThrow(/readable license differs/u);
            fs.unlinkSync(file);
            expect(verify).toThrow();
            fs.writeFileSync(file, original, { mode: 0o644 });
        }
        expect(verify).not.toThrow();
        for (const [file, rejectedMode, acceptedMode] of [
            [path.join(root, 'Voboost Installer.app/Contents/Resources'), 0o700, 0o755],
            [
                path.join(root, 'Voboost Installer.app/Contents/MacOS/voboost-installer'),
                0o700,
                0o755,
            ],
            [path.join(root, 'Voboost Installer.app/Contents/Resources/LICENSE'), 0o600, 0o644],
        ] as const) {
            fs.chmodSync(file, rejectedMode);
            expect(verify).toThrow(/mode differs/u);
            fs.chmodSync(file, acceptedMode);
        }
        expect(verify).not.toThrow();
    });

    it('bundles the full Platform Tools notice only on Windows, not native macOS', () => {
        const value = fixture();
        const license = fs.readFileSync(
            path.join(import.meta.dirname, '../src-tauri/resources/adb/ADB-LICENSE.txt')
        );
        expect(license.toString('utf8')).toContain('Apache License');
        const licenseSha256 = crypto.createHash('sha256').update(license).digest('hex');

        const adbDirectory = path.join(value.root, 'windows-adb');
        fs.mkdirSync(adbDirectory);
        for (const name of ['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe']) {
            fs.writeFileSync(path.join(adbDirectory, name), name);
        }
        const windows = path.join(value.root, 'windows.exe');
        buildExecutablePackage({
            target: 'windows',
            executable: value.executable,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output: windows,
            windowsAdbDirectory: adbDirectory,
        });
        expect(
            inspectExecutablePackage(windows).entries.find(
                (entry) => entry.name === 'ADB-LICENSE.txt'
            )?.sha256
        ).toBe(licenseSha256);

        const application = path.join(value.root, 'license-input.app');
        const executable = path.join(application, 'Contents/MacOS/voboost-installer');
        fs.mkdirSync(path.dirname(executable), { recursive: true });
        fs.writeFileSync(executable, 'universal', { mode: 0o755 });
        fs.writeFileSync(path.join(application, 'Contents/Info.plist'), '<plist/>');
        const root = path.join(value.root, 'mac-root');
        stageMacPackage({
            application,
            closure: value.closure,
            manifestPublicKey: value.publicKey,
            output: root,
            runCommand: () => ({ status: 0, stdout: 'x86_64 arm64\n', stderr: '' }),
        });
        for (const name of ['adb', 'ADB-LICENSE.txt']) {
            expect(
                fs.existsSync(path.join(root, 'Voboost Installer.app/Contents/Resources', name))
            ).toBe(false);
        }
    });
});
