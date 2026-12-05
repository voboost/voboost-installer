import crypto from 'node:crypto';
import { SOURCE_FILES } from './source-inputs.ts';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { runProcess, ProcessExitError, type ProcessRunner } from './lib-process.ts';

import {
    LINUX_LICENSE_NAMES,
    WINDOWS_LICENSE_NAMES,
    MAC_LICENSE_NAMES,
    LICENSE_IDENTITIES,
    copyReadableLicenses,
    verifyReadableLicenses,
} from './readable-licenses.ts';

const PACKAGE_MAGIC = Buffer.from('VBOOSTPKG1', 'ascii');
const COPY_BUFFER_BYTES = 64 * 1024;
const WINDOWS_ADB = ['AdbWinApi.dll', 'AdbWinUsbApi.dll', 'adb.exe'] as const;
const ADB_LICENSE_NAME = 'ADB-LICENSE.txt';
const MAC_ICON_NAME = 'icon.icns';
const MAC_ICON_SHA256 = 'f58a4f34264dfc0509bee18f751f880047f8eca9f00daf56dbaa56b7ee9ef2f6';
const MAC_ICON_SOURCE = path.resolve(import.meta.dirname, '../../src-tauri/icons/icon.icns');
const PINNED_ADB_LICENSE = path.resolve(
    import.meta.dirname,
    '../../src-tauri/resources/adb/ADB-LICENSE.txt'
);

interface ManifestArtifact {
    file: string;
    size: number;
    sha256: string;
}

interface ProductManifest {
    schemaVersion: 1;
    releaseIdentity: string;
    artifacts: ManifestArtifact[];
}

interface PackageEntry {
    name: string;
    offset: number;
    size: number;
    compression: 'none';
    sha256: string;
}

interface PackageTable {
    schemaVersion: 1;
    payloadStart: number;
    entries: PackageEntry[];
}

function sha256(file: string): string {
    const descriptor = fs.openSync(file, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0));
    try {
        const hash = crypto.createHash('sha256');
        const buffer = Buffer.allocUnsafe(COPY_BUFFER_BYTES);
        let offset = 0;
        for (;;) {
            const read = fs.readSync(descriptor, buffer, 0, buffer.length, offset);
            if (read === 0) break;
            hash.update(buffer.subarray(0, read));
            offset += read;
        }
        return hash.digest('hex');
    } finally {
        fs.closeSync(descriptor);
    }
}

function regular(file: string, label: string): fs.Stats {
    const metadata = fs.lstatSync(file, { throwIfNoEntry: false });
    if (!metadata?.isFile() || metadata.isSymbolicLink() || metadata.size <= 0) {
        throw new Error(`${label} must be a non-empty non-symlink regular file`);
    }
    return metadata;
}

function basename(name: string): void {
    if (
        name.length === 0 ||
        name.length > 255 ||
        name === '.' ||
        name === '..' ||
        name.includes('/') ||
        name.includes('\\') ||
        name.includes('\0')
    ) {
        throw new Error(`Unsafe package basename: ${name}`);
    }
}

export function verifyProductClosure(
    closure: string,
    manifestPublicKey: string,
    allowedHostFiles: readonly string[] = []
): ProductManifest {
    const manifestPath = path.join(closure, 'voboost.json');
    const signaturePath = path.join(closure, 'voboost.json.sig');
    const manifestBytes = fs.readFileSync(manifestPath);
    const signature = fs.readFileSync(signaturePath);
    if (
        manifestBytes.length === 0 ||
        manifestBytes.length > 4 * 1024 * 1024 ||
        manifestBytes.at(-1) !== 0x0a ||
        signature.length !== 64
    ) {
        throw new Error('Product manifest byte envelope differs');
    }
    const manifest = JSON.parse(manifestBytes.toString('utf8')) as ProductManifest;
    if (`${JSON.stringify(manifest)}\n` !== manifestBytes.toString('utf8')) {
        throw new Error('Product manifest is not canonical compact JSON');
    }
    if (
        manifest.schemaVersion !== 1 ||
        typeof manifest.releaseIdentity !== 'string' ||
        !Array.isArray(manifest.artifacts) ||
        manifest.artifacts.length === 0
    ) {
        throw new Error('Product manifest shape differs');
    }
    const publicKey = crypto.createPublicKey(fs.readFileSync(manifestPublicKey));
    if (!crypto.verify(null, manifestBytes, publicKey, signature)) {
        throw new Error('Product manifest signature is invalid');
    }
    const expected = new Set(['voboost.json', 'voboost.json.sig']);
    for (const artifact of manifest.artifacts) {
        basename(artifact.file);
        if (
            expected.has(artifact.file) ||
            !Number.isSafeInteger(artifact.size) ||
            artifact.size <= 0 ||
            !/^[0-9a-f]{64}$/u.test(artifact.sha256)
        ) {
            throw new Error(`Product artifact metadata differs: ${artifact.file}`);
        }
        expected.add(artifact.file);
        const file = path.join(closure, artifact.file);
        const metadata = regular(file, `Product artifact ${artifact.file}`);
        if (metadata.size !== artifact.size || sha256(file) !== artifact.sha256) {
            throw new Error(`Product artifact identity differs: ${artifact.file}`);
        }
    }
    const actual = fs
        .readdirSync(closure)
        .filter((name) => !allowedHostFiles.includes(name))
        .sort();
    if (actual.join('\n') !== [...expected].sort().join('\n')) {
        throw new Error('Product closure inventory differs from voboost.json');
    }
    return manifest;
}

function copyStream(source: string, output: number, offset: number): number {
    const input = fs.openSync(source, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0));
    const buffer = Buffer.allocUnsafe(COPY_BUFFER_BYTES);
    let inputOffset = 0;
    let outputOffset = offset;
    try {
        for (;;) {
            const read = fs.readSync(input, buffer, 0, buffer.length, inputOffset);
            if (read === 0) break;
            fs.writeSync(output, buffer, 0, read, outputOffset);
            inputOffset += read;
            outputOffset += read;
        }
        return outputOffset;
    } finally {
        fs.closeSync(input);
    }
}

export function buildExecutablePackage(options: {
    target: 'windows' | 'linux';
    executable: string;
    closure: string;
    manifestPublicKey: string;
    output: string;
    windowsAdbDirectory?: string;
}): string {
    const manifest = verifyProductClosure(options.closure, options.manifestPublicKey);
    const executableSize = regular(options.executable, 'Installer executable').size;
    if (fs.existsSync(options.output)) throw new Error('Portable executable output already exists');
    const sources = new Map<string, string>();
    for (const name of [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((row) => row.file),
    ]) {
        sources.set(name, path.join(options.closure, name));
    }
    if (options.target === 'windows' && !options.windowsAdbDirectory) {
        throw new Error('Windows executable package requires the exact ADB runtime directory');
    }
    if (options.target === 'linux' && options.windowsAdbDirectory) {
        throw new Error('Linux executable package forbids a Windows ADB runtime overlay');
    }
    if (options.windowsAdbDirectory) {
        const actualRuntime = fs.readdirSync(options.windowsAdbDirectory).sort();
        if (actualRuntime.join('\n') !== [...WINDOWS_ADB].sort().join('\n')) {
            throw new Error('Windows ADB runtime directory must contain the exact fixed trio');
        }
        for (const name of WINDOWS_ADB) {
            sources.set(name, path.join(options.windowsAdbDirectory, name));
        }
        sources.set(ADB_LICENSE_NAME, PINNED_ADB_LICENSE);
        const licenses = path.resolve(import.meta.dirname, '../../src-tauri/resources/licenses');
        verifyReadableLicenses(licenses, WINDOWS_LICENSE_NAMES);
        for (const name of WINDOWS_LICENSE_NAMES) sources.set(name, path.join(licenses, name));
    }
    const names = [...sources.keys()].sort();
    const output = fs.openSync(options.output, 'wx', 0o755);
    try {
        let offset = copyStream(options.executable, output, 0);
        if (offset !== executableSize)
            throw new Error('Installer executable changed while copying');
        const entries: PackageEntry[] = [];
        for (const name of names) {
            basename(name);
            const source = sources.get(name)!;
            const metadata = regular(source, `Packaged entry ${name}`);
            const start = offset;
            offset = copyStream(source, output, offset);
            if (offset - start !== metadata.size) {
                throw new Error(`Packaged entry changed while copying: ${name}`);
            }
            entries.push({
                name,
                offset: start,
                size: metadata.size,
                compression: 'none',
                sha256: sha256(source),
            });
        }
        const table: PackageTable = {
            schemaVersion: 1,
            payloadStart: executableSize,
            entries,
        };
        const tableBytes = Buffer.from(`${JSON.stringify(table)}\n`);
        fs.writeSync(output, tableBytes, 0, tableBytes.length, offset);
        const length = Buffer.alloc(8);
        length.writeBigUInt64LE(BigInt(tableBytes.length));
        fs.writeSync(output, length, 0, length.length, offset + tableBytes.length);
        fs.writeSync(
            output,
            PACKAGE_MAGIC,
            0,
            PACKAGE_MAGIC.length,
            offset + tableBytes.length + length.length
        );
        fs.fsyncSync(output);
    } catch (error) {
        fs.closeSync(output);
        fs.rmSync(options.output, { force: true });
        throw error;
    }
    fs.closeSync(output);
    return options.output;
}

export function inspectExecutablePackage(executable: string): PackageTable {
    const bytes = fs.readFileSync(executable);
    if (!bytes.subarray(-PACKAGE_MAGIC.length).equals(PACKAGE_MAGIC)) {
        throw new Error('Executable package magic differs');
    }
    const lengthAt = bytes.length - PACKAGE_MAGIC.length - 8;
    const tableLength = Number(bytes.readBigUInt64LE(lengthAt));
    const tableAt = lengthAt - tableLength;
    if (!Number.isSafeInteger(tableAt) || tableAt <= 0)
        throw new Error('Executable package table bound differs');
    const tableBytes = bytes.subarray(tableAt, lengthAt);
    const table = JSON.parse(tableBytes.toString('utf8')) as PackageTable;
    if (`${JSON.stringify(table)}\n` !== tableBytes.toString('utf8')) {
        throw new Error('Executable package table is not canonical');
    }
    if (
        table.schemaVersion !== 1 ||
        !Number.isSafeInteger(table.payloadStart) ||
        table.payloadStart <= 0 ||
        !Array.isArray(table.entries) ||
        table.entries.length === 0
    ) {
        throw new Error('Executable package table shape differs');
    }
    let offset = table.payloadStart;
    let previous = '';
    for (const entry of table.entries) {
        basename(entry.name);
        if (
            entry.name <= previous ||
            !Number.isSafeInteger(entry.offset) ||
            !Number.isSafeInteger(entry.size) ||
            entry.size <= 0 ||
            entry.offset !== offset ||
            entry.compression !== 'none' ||
            !/^[0-9a-f]{64}$/u.test(entry.sha256) ||
            entry.offset + entry.size > tableAt ||
            sha256Slice(bytes.subarray(entry.offset, entry.offset + entry.size)) !== entry.sha256
        ) {
            throw new Error(`Executable package entry differs: ${entry.name}`);
        }
        previous = entry.name;
        offset += entry.size;
    }
    if (offset !== tableAt) throw new Error('Executable package payload boundary differs');
    return table;
}

function executableEntry(executable: string, entry: PackageEntry, maximum: number): Buffer {
    if (entry.size > maximum) {
        throw new Error(`Executable package entry exceeds bound: ${entry.name}`);
    }
    const descriptor = fs.openSync(
        executable,
        fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0)
    );
    try {
        const bytes = Buffer.alloc(entry.size);
        const read = fs.readSync(descriptor, bytes, 0, bytes.length, entry.offset);
        if (read !== bytes.length || sha256Slice(bytes) !== entry.sha256) {
            throw new Error(`Executable package entry changed: ${entry.name}`);
        }
        return bytes;
    } finally {
        fs.closeSync(descriptor);
    }
}

function sha256Slice(bytes: Buffer): string {
    return crypto.createHash('sha256').update(bytes).digest('hex');
}

function requiredOutput(result: ReturnType<ProcessRunner>, label: string): string {
    if (!result) throw new Error(`${label} did not return verifiable output`);
    return result.stdout.trim();
}

function requireUniversal(file: string, run: ProcessRunner): void {
    regular(file, 'Universal macOS executable');
    const architectures = requiredOutput(run('lipo', ['-archs', file]), 'lipo')
        .split(/\s+/u)
        .sort()
        .join(' ');
    if (architectures !== 'arm64 x86_64') {
        throw new Error(`macOS executable is not universal: ${file}`);
    }
}

export type MacArchitecture = 'arm64' | 'x86_64';

function requireMacArchitecture(
    file: string,
    run: ProcessRunner,
    architecture?: MacArchitecture
): void {
    if (!architecture) return requireUniversal(file, run);
    if (architecture !== 'arm64' && architecture !== 'x86_64') {
        throw new Error('Unsupported macOS package architecture');
    }
    regular(file, 'macOS executable');
    const result = run('lipo', ['-archs', file]);
    if (!result || result.status !== 0 || result.stdout.trim() !== architecture) {
        throw new Error(`macOS executable architecture differs: expected ${architecture}: ${file}`);
    }
}

function verifyCatalogFixture(publicKeyPath: string, signaturePath: string): void {
    const key = crypto.createPublicKey(fs.readFileSync(publicKeyPath));
    const signature = fs.readFileSync(signaturePath);
    if (
        signature.length !== 64 ||
        !crypto.verify(
            null,
            Buffer.from('voboost-role-trust-fixture-v1:release-catalog\n'),
            key,
            signature
        )
    ) {
        throw new Error('Release-catalog role fixture does not match the product manifest key');
    }
}

function verifyHeadlessDryRun(
    run: ProcessRunner,
    command: string,
    label: 'Install' | 'Restore' | 'Uninstall' | 'Status' | 'Startup mode' | 'Logs',
    args: readonly string[]
): void {
    const result = run(command, args);
    const expected = `${label} dry-run completed; no ADB binary was resolved and no device operation was performed.\n`;
    if (!result || result.stdout !== expected || result.stderr !== '') {
        throw new Error(`macOS ${label.toLowerCase()} dry-run output differs`);
    }
}

function verifyPackagedProduct(run: ProcessRunner, command: string, releaseIdentity: string): void {
    const result = run(command, ['--verify-package']);
    const expected = `${releaseIdentity}: exact offline closure verified\n`;
    if (!result || result.status !== 0 || result.stdout !== expected || result.stderr !== '') {
        throw new Error('macOS packaged product verification output differs');
    }
}

function requireMode(file: string, type: 'directory' | 'file', mode: number): void {
    const metadata = fs.lstatSync(file, { throwIfNoEntry: false });
    const matchesType = type === 'directory' ? metadata?.isDirectory() : metadata?.isFile();
    const actualMode = metadata ? metadata.mode & 0o777 : -1;
    if (!matchesType || metadata?.isSymbolicLink() || actualMode !== mode) {
        throw new Error(
            `macOS package ${type} mode differs: ${file} must be ${mode.toString(8).padStart(4, '0')}`
        );
    }
}

function setMode(file: string, mode: number): void {
    fs.chmodSync(file, mode);
}

function setMacPackageModes(root: string, closureNames: readonly string[]): void {
    const application = path.join(root, 'Voboost Installer.app');
    const contents = path.join(application, 'Contents');
    const macos = path.join(contents, 'MacOS');
    const resources = path.join(contents, 'Resources');
    for (const directory of [root, application, contents, macos, resources]) {
        setMode(directory, 0o755);
    }
    for (const file of [path.join(macos, 'voboost-installer')]) {
        setMode(file, 0o755);
    }
    for (const file of [
        path.join(contents, 'Info.plist'),
        path.join(resources, MAC_ICON_NAME),
        ...MAC_LICENSE_NAMES.map((name) => path.join(resources, name)),
        ...closureNames.map((name) => path.join(resources, name)),
    ]) {
        setMode(file, 0o644);
    }
}

function setMacSignatureModes(application: string): void {
    const signature = path.join(application, 'Contents/_CodeSignature');
    setMode(signature, 0o755);
    setMode(path.join(signature, 'CodeResources'), 0o644);
}

/// Verifies the Finder-facing contract on a mounted image volume: the root CLI
/// symlink exists for terminal use but must stay hidden from the GUI volume, so
/// a visible or missing UF_HIDDEN flag on the remounted image is a packaging
/// defect. The flag is set inside the read/write HFS volume before conversion
/// because the UDZO `-srcfolder` copy engine drops chflags from the source tree.
function verifyCliHiddenFromFinder(cli: string, run: ProcessRunner): void {
    const flags = run('stat', ['-f', '%Sf', cli]);
    if (!flags || flags.status !== 0 || !flags.stdout.trim().split(',').includes('hidden')) {
        throw new Error('macOS CLI symlink is not hidden from Finder');
    }
}

function rejectMacSourcePayloads(root: string): void {
    for (const entry of fs.readdirSync(root, { withFileTypes: true })) {
        const file = path.join(root, entry.name);
        if (SOURCE_FILES.some((name) => name.toLowerCase() === entry.name.toLowerCase())) {
            throw new Error(`macOS package must not contain a source payload: ${file}`);
        }
        if (entry.isDirectory()) rejectMacSourcePayloads(file);
    }
}

export function verifyMacPackageRoot(options: {
    root: string;
    architecture?: MacArchitecture;
    manifestPublicKey: string;
    roleFixtureSignatures: readonly [string, string, string];
    run: ProcessRunner;
}): void {
    rejectMacSourcePayloads(options.root);
    const expectedRoot = ['Voboost Installer.app', 'voboost-installer'];
    const actualRoot = fs.readdirSync(options.root).sort();
    if (actualRoot.join('\n') !== expectedRoot.sort().join('\n')) {
        throw new Error(`macOS image root inventory differs: [${actualRoot.join(', ')}]`);
    }
    const application = path.join(options.root, 'Voboost Installer.app');
    const contents = path.join(application, 'Contents');
    const macos = path.join(contents, 'MacOS');
    const executable = path.join(application, 'Contents/MacOS/voboost-installer');
    const cli = path.join(options.root, 'voboost-installer');
    if (fs.readdirSync(application).join('\n') !== 'Contents') {
        throw new Error('macOS application inventory differs');
    }
    const cliMetadata = fs.lstatSync(cli);
    if (
        !cliMetadata.isSymbolicLink() ||
        fs.readlinkSync(cli) !== 'Voboost Installer.app/Contents/MacOS/voboost-installer' ||
        fs.realpathSync(cli) !== fs.realpathSync(executable)
    ) {
        throw new Error('macOS CLI does not resolve to the GUI application executable bytes');
    }
    const resources = path.join(application, 'Contents/Resources');
    const manifest = verifyProductClosure(resources, options.manifestPublicKey, [
        ...MAC_LICENSE_NAMES,
        MAC_ICON_NAME,
    ]);
    verifyReadableLicenses(resources, MAC_LICENSE_NAMES);
    regular(path.join(resources, MAC_ICON_NAME), 'macOS application icon');
    if (sha256(path.join(resources, MAC_ICON_NAME)) !== MAC_ICON_SHA256) {
        throw new Error('Packaged macOS icon differs from the pinned official identity');
    }
    const closureNames = [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((artifact) => artifact.file),
    ];
    for (const directory of [options.root, application, contents, macos, resources]) {
        requireMode(directory, 'directory', 0o755);
    }
    if (
        fs.readdirSync(contents).sort().join('\n') !==
        ['Info.plist', 'MacOS', 'Resources', '_CodeSignature'].sort().join('\n')
    ) {
        throw new Error('macOS application Contents inventory differs');
    }
    if (fs.readdirSync(macos).join('\n') !== 'voboost-installer') {
        throw new Error('macOS application executable inventory differs');
    }
    const signature = path.join(contents, '_CodeSignature');
    if (fs.readdirSync(signature).join('\n') !== 'CodeResources') {
        throw new Error('macOS code signature inventory differs');
    }
    requireMode(signature, 'directory', 0o755);
    for (const file of [executable]) {
        requireMode(file, 'file', 0o755);
    }
    for (const file of [
        path.join(contents, 'Info.plist'),
        path.join(resources, MAC_ICON_NAME),
        ...MAC_LICENSE_NAMES.map((name) => path.join(resources, name)),
        ...closureNames.map((name) => path.join(resources, name)),
        path.join(signature, 'CodeResources'),
    ]) {
        requireMode(file, 'file', 0o644);
    }
    requireMacArchitecture(executable, options.run, options.architecture);
    const backend = options.run(executable, ['--adb-backend']);
    if (
        !backend ||
        backend.status !== 0 ||
        backend.stdout !== 'direct\n' ||
        backend.stderr !== ''
    ) {
        throw new Error('macOS package requires the direct IOKit ADB backend');
    }
    const plist = path.join(application, 'Contents/Info.plist');
    for (const [key, expected] of [
        ['CFBundleDisplayName', 'Voboost Installer'],
        ['CFBundleName', 'Voboost Installer'],
        ['CFBundleExecutable', 'voboost-installer'],
        ['CFBundleIconFile', MAC_ICON_NAME],
    ] as const) {
        const actual = requiredOutput(
            options.run('/usr/libexec/PlistBuddy', ['-c', `Print :${key}`, plist]),
            key
        );
        if (actual !== expected) throw new Error(`macOS ${key} differs`);
    }
    options.run(executable, ['--verify-embedded-role-roots', ...options.roleFixtureSignatures]);
    options.run('codesign', ['--verify', '--strict', application]);
    verifyPackagedProduct(options.run, executable, manifest.releaseIdentity);
    verifyPackagedProduct(options.run, cli, manifest.releaseIdentity);
    verifyHeadlessDryRun(options.run, executable, 'Install', ['--install', '--dry-run']);
    verifyHeadlessDryRun(options.run, cli, 'Install', ['--install', '--dry-run']);
    verifyHeadlessDryRun(options.run, cli, 'Restore', ['--restore', '--dry-run']);
    verifyHeadlessDryRun(options.run, cli, 'Uninstall', ['--uninstall', '--dry-run']);
    verifyHeadlessDryRun(options.run, cli, 'Status', ['--status', '--dry-run']);
    verifyHeadlessDryRun(options.run, cli, 'Startup mode', ['--mode', 'hidden', '--dry-run']);
    const logOutput = path.join(options.root, '.voboost-dry-run-must-not-exist');
    verifyHeadlessDryRun(options.run, cli, 'Logs', ['--logs', logOutput, '--dry-run']);
    if (fs.existsSync(logOutput)) {
        throw new Error('macOS logs dry-run wrote host output');
    }
}

function macResourceGroup(name: string, key: string): number {
    if (MAC_LICENSE_NAMES.includes(name)) return 0;
    if (/\.(?:json|sig|rc|txt|md)$/u.test(key)) return 1;
    if (key.endsWith('.kzb')) return 2;
    if (key.endsWith('.dex')) return 3;
    if (key.endsWith('.apk')) return 4;
    if (key.includes('cluster')) return 5;
    if (key.startsWith('libimplant-')) return 6;
    if (key.startsWith('voboost-')) return 7;
    return 8;
}

function copyMacPackageVolume(source: string, mount: string, run: ProcessRunner): void {
    const application = 'Voboost Installer.app';
    const contents = path.join(application, 'Contents');
    const signature = path.join(contents, '_CodeSignature');
    const macos = path.join(contents, 'MacOS');
    const resources = path.join(contents, 'Resources');
    const directoryList = path.join(path.dirname(source), 'directories.txt');
    const bom = path.join(path.dirname(source), 'directories.bom');
    const metadataFlags = ['--rsrc', '--extattr', '--acl', '--qtn'];
    fs.writeFileSync(
        directoryList,
        [
            '.',
            ...[application, contents, signature, macos, resources].map(
                (directory) => `./${directory}`
            ),
        ].join('\n') + '\n',
        { flag: 'wx' }
    );
    // Populate only the bundle directories, including their metadata. Writing
    // neighboring resources together then improves compression in the ULMO blocks.
    run('mkbom', ['-s', '-i', directoryList, bom]);
    run('ditto', [...metadataFlags, '--bom', bom, source, mount]);
    const resourceFiles = fs
        .readdirSync(path.join(source, resources))
        .map((name) => {
            const key = name.toLowerCase();
            return { name, order: `${macResourceGroup(name, key)}:${key}` };
        })
        .sort((left, right) => {
            if (left.order < right.order) return -1;
            if (left.order > right.order) return 1;
            return 0;
        });
    for (const file of [
        path.join(signature, 'CodeResources'),
        path.join(macos, 'voboost-installer'),
        ...resourceFiles.map(({ name }) => path.join(resources, name)),
        path.join(contents, 'Info.plist'),
    ]) {
        run('ditto', [...metadataFlags, path.join(source, file), path.join(mount, file)]);
    }
    // ditto follows a symlink passed directly as an argument.
    run('cp', [
        '-RPp',
        path.join(source, 'voboost-installer'),
        path.join(mount, 'voboost-installer'),
    ]);
}

export function buildMacDmg(options: {
    application: string;
    architecture?: MacArchitecture;
    closure: string;
    manifestPublicKey: string;
    roleFixtureSignatures: readonly [string, string, string];
    output: string;
    runCommand?: ProcessRunner;
}): string {
    if (!path.isAbsolute(options.output) || fs.existsSync(options.output)) {
        throw new Error('macOS DMG output must be a new absolute path');
    }
    for (const signature of options.roleFixtureSignatures) {
        regular(signature, 'Role fixture signature');
    }
    verifyCatalogFixture(options.manifestPublicKey, options.roleFixtureSignatures[0]);
    const selectedManifest = fs.readFileSync(path.join(options.closure, 'voboost.json'));
    const selectedSignature = fs.readFileSync(path.join(options.closure, 'voboost.json.sig'));
    const manifest = verifyProductClosure(options.closure, options.manifestPublicKey);
    if (
        !fs.readFileSync(path.join(options.closure, 'voboost.json')).equals(selectedManifest) ||
        !fs.readFileSync(path.join(options.closure, 'voboost.json.sig')).equals(selectedSignature)
    ) {
        throw new Error('macOS selected closure changed during verification');
    }
    const selectedNames = [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((artifact) => artifact.file),
    ];
    const verifySelectedClosure = (root: string): void => {
        // Preserve the verified input identity throughout packaging, including
        // when another independently valid closure has the same release name.
        verifyProductClosure(options.closure, options.manifestPublicKey);
        if (
            !fs.readFileSync(path.join(options.closure, 'voboost.json')).equals(selectedManifest) ||
            !fs
                .readFileSync(path.join(options.closure, 'voboost.json.sig'))
                .equals(selectedSignature)
        ) {
            throw new Error('macOS selected closure changed during packaging');
        }
        const resources = path.join(root, 'Voboost Installer.app/Contents/Resources');
        for (const name of selectedNames) {
            if (
                !fs
                    .readFileSync(path.join(options.closure, name))
                    .equals(fs.readFileSync(path.join(resources, name)))
            ) {
                throw new Error(`macOS selected closure bytes differ: ${name}`);
            }
        }
    };
    const architectureSuffix = options.architecture ? `-${options.architecture}` : '';
    if (
        path.basename(options.output) !==
        `voboost-installer-${manifest.releaseIdentity}${architectureSuffix}.dmg`
    ) {
        throw new Error('macOS DMG output name differs from the product release identity');
    }
    const run = options.runCommand ?? runProcess;
    fs.mkdirSync(path.dirname(options.output), { recursive: true });
    const temporary = fs.mkdtempSync(
        path.join(path.dirname(options.output), '.voboost-macos-package-')
    );
    const source = path.join(temporary, 'source');
    const mount = path.join(temporary, 'mount');
    const verifyMount = path.join(temporary, 'verify-mount');
    const image = path.join(temporary, 'image.sparseimage');
    let attachedMount: string | null = null;
    let detachFailed = false;
    let published = false;
    let primaryError: unknown;
    let cleanupFailure: unknown;
    const detachOwnedMount = (): void => {
        const ownedMount = attachedMount;
        if (ownedMount === null || (ownedMount !== mount && ownedMount !== verifyMount)) {
            throw new Error('macOS package cleanup mount identity differs');
        }
        for (let attempt = 0; attempt < 4; attempt += 1) {
            try {
                const result = run('hdiutil', ['detach', ownedMount]);
                if (result && result.status !== 0) {
                    throw new ProcessExitError(
                        `hdiutil detach failed: ${result.stderr}`,
                        result.status
                    );
                }
                attachedMount = null;
                return;
            } catch (error) {
                // EBUSY is the observed transient. Never force or detach another volume.
                if (!(error instanceof ProcessExitError) || error.status !== 16 || attempt === 3) {
                    detachFailed = true;
                    throw error;
                }
                Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 250);
            }
        }
    };
    try {
        stageMacPackage({ ...options, output: source, runCommand: run });
        const application = path.join(source, 'Voboost Installer.app');
        run('codesign', ['--force', '--options', 'runtime', '--sign', '-', application]);
        setMacSignatureModes(application);
        verifyMacPackageRoot({
            root: source,
            architecture: options.architecture,
            manifestPublicKey: options.manifestPublicKey,
            roleFixtureSignatures: options.roleFixtureSignatures,
            run,
        });
        verifySelectedClosure(source);
        fs.mkdirSync(path.dirname(options.output), { recursive: true });
        // Build the volume as a read/write HFS image first: the UF_HIDDEN flag
        // of the root CLI symlink must be recorded inside a real HFS volume,
        // because the `-srcfolder` copy engine of a direct UDZO create drops
        // chflags on the way into the image.
        const applicationBytes = fs
            .readdirSync(application, { recursive: true, withFileTypes: false })
            .reduce((total, entry) => {
                const metadata = fs.statSync(path.join(application, entry as string), {
                    throwIfNoEntry: false,
                });
                return total + (metadata ? metadata.size : 0);
            }, 0);
        const size = 64 * 1024 * 1024 + 2 * applicationBytes;
        run(
            'hdiutil',
            [
                'create',
                '-size',
                String(size),
                '-volname',
                'Voboost',
                '-type',
                'SPARSE',
                '-fs',
                'HFS+',
                image,
            ],
            { inherit: true }
        );
        const attachWritableMount = (): void => {
            run('hdiutil', ['attach', '-nobrowse', image, '-mountpoint', mount], {
                inherit: true,
            });
            attachedMount = mount;
        };
        attachWritableMount();
        // fseventsd reads no_log when the volume mounts. Install the marker
        // on this temporary volume before the attach used for packaging.
        const eventDirectory = path.join(mount, '.fseventsd');
        fs.mkdirSync(eventDirectory, { recursive: true });
        fs.closeSync(fs.openSync(path.join(eventDirectory, 'no_log'), 'a'));
        detachOwnedMount();
        attachWritableMount();
        copyMacPackageVolume(source, mount, run);
        // The freshly formatted HFS+ volume carries the kernel's .fseventsd
        // bookkeeping directory; remove it so the shipped image root holds
        // exactly the staged inventory and nothing else. macOS can also drop
        // Finder/Spotlight bookkeeping onto the mounted volume asynchronously,
        // so those entries are removed here as well.
        const removeVolumeBookkeeping = (): void => {
            for (const bookkeeping of [
                '.fseventsd',
                '.DS_Store',
                '.Trashes',
                '.Spotlight-V',
                '.TemporaryItems',
            ]) {
                fs.rmSync(path.join(mount, bookkeeping), {
                    recursive: true,
                    force: true,
                });
            }
        };
        removeVolumeBookkeeping();
        verifyMacPackageRoot({
            root: mount,
            architecture: options.architecture,
            manifestPublicKey: options.manifestPublicKey,
            roleFixtureSignatures: options.roleFixtureSignatures,
            run,
        });
        verifySelectedClosure(mount);
        const cli = path.join(mount, 'voboost-installer');
        const hidden = run('chflags', ['-h', 'hidden', cli]);
        if (!hidden || hidden.status !== 0) {
            throw new Error('macOS CLI symlink could not be hidden from Finder');
        }
        // Remove any remaining host bookkeeping before detaching the image.
        removeVolumeBookkeeping();
        detachOwnedMount();
        const compressed = path.join(temporary, 'compressed.dmg');
        run(
            'hdiutil',
            [
                'convert',
                image,
                '-format',
                'ULMO',
                '-imagekey',
                'udif-chunk-size=8192',
                '-o',
                compressed,
            ],
            { inherit: true }
        );
        regular(compressed, 'ULMO DMG');
        fs.linkSync(compressed, options.output);
        published = true;
        regular(options.output, 'macOS DMG');
        run('hdiutil', ['verify', options.output], { inherit: true });
        fs.mkdirSync(verifyMount);
        run(
            'hdiutil',
            ['attach', '-readonly', '-nobrowse', '-mountpoint', verifyMount, options.output],
            { inherit: true }
        );
        attachedMount = verifyMount;
        verifyMacPackageRoot({
            root: verifyMount,
            architecture: options.architecture,
            manifestPublicKey: options.manifestPublicKey,
            roleFixtureSignatures: options.roleFixtureSignatures,
            run,
        });
        verifySelectedClosure(verifyMount);
        verifyCliHiddenFromFinder(path.join(verifyMount, 'voboost-installer'), run);
    } catch (error) {
        primaryError = error;
        throw error;
    } finally {
        try {
            if (attachedMount && !detachFailed) detachOwnedMount();
        } catch (cleanupError) {
            cleanupFailure = cleanupError;
            console.error(`macOS package cleanup failed; retained ${temporary}:`, cleanupError);
        } finally {
            // A mounted image (including its output backing file) must remain recoverable.
            if (!attachedMount) {
                if (primaryError !== undefined && published)
                    fs.rmSync(options.output, { force: true });
                fs.rmSync(temporary, { recursive: true, force: true });
            } else {
                console.error(`macOS package mount remains attached; retained ${temporary}`);
            }
        }
    }
    if (cleanupFailure !== undefined) throw cleanupFailure;
    return options.output;
}

const TAR_BLOCK_BYTES = 512;
const TAR_TRAILER_BYTES = TAR_BLOCK_BYTES * 2;
const MAX_LINUX_ARCHIVE_BYTES = 512 * 1024 * 1024;

function writeTarOctal(header: Buffer, offset: number, length: number, value: number): void {
    const encoded = value.toString(8).padStart(length - 1, '0');
    if (encoded.length !== length - 1) throw new Error('Linux tar numeric field overflows');
    header.write(encoded, offset, length - 1, 'ascii');
    header[offset + length - 1] = 0;
}

function tarEntry(name: string, data: Buffer, mode: number): Buffer {
    const header = Buffer.alloc(TAR_BLOCK_BYTES);
    header.write(name, 0, 100, 'ascii');
    writeTarOctal(header, 100, 8, mode);
    writeTarOctal(header, 108, 8, 0);
    writeTarOctal(header, 116, 8, 0);
    writeTarOctal(header, 124, 12, data.length);
    writeTarOctal(header, 136, 12, 0);
    header.fill(0x20, 148, 156);
    header[156] = 0x30;
    header.write('ustar\0', 257, 6, 'ascii');
    header.write('00', 263, 2, 'ascii');
    header.write('root', 265, 4, 'ascii');
    header.write('root', 297, 4, 'ascii');
    header.write(
        header
            .reduce((sum, byte) => sum + byte, 0)
            .toString(8)
            .padStart(6, '0'),
        148,
        6,
        'ascii'
    );
    header[154] = 0;
    header[155] = 0x20;
    return Buffer.concat([header, data, Buffer.alloc((512 - (data.length % 512)) % 512)]);
}

function writeSingleEntryTar(executable: string, output: string): string {
    const metadata = regular(executable, 'Linux packaged executable');
    if (metadata.size > MAX_LINUX_ARCHIVE_BYTES || (metadata.mode & 0o111) === 0) {
        throw new Error('Linux packaged executable size or mode differs');
    }
    const licenses = path.resolve(import.meta.dirname, '../../src-tauri/resources/licenses');
    verifyReadableLicenses(licenses, LINUX_LICENSE_NAMES);
    const entries = [
        tarEntry('voboost-installer', fs.readFileSync(executable), 0o755),
        ...LINUX_LICENSE_NAMES.map((name) =>
            tarEntry(name, fs.readFileSync(path.join(licenses, name)), 0o644)
        ),
    ];
    fs.writeFileSync(output, Buffer.concat([...entries, Buffer.alloc(TAR_TRAILER_BYTES)]), {
        flag: 'wx',
        mode: 0o644,
    });
    return output;
}

function tarString(bytes: Buffer, offset: number, length: number): string {
    const field = bytes.subarray(offset, offset + length);
    const end = field.indexOf(0);
    return field.subarray(0, end < 0 ? field.length : end).toString('ascii');
}

function tarOctal(bytes: Buffer, offset: number, length: number): number {
    const value = tarString(bytes, offset, length);
    if (!/^[0-7]+$/u.test(value)) throw new Error('Linux tar numeric field differs');
    const parsed = Number.parseInt(value, 8);
    if (!Number.isSafeInteger(parsed)) throw new Error('Linux tar numeric field overflows');
    return parsed;
}

function decompressBzip2(archive: string): Buffer {
    const result = spawnSync('bzip2', ['-dc', '--', archive], {
        encoding: null,
        shell: false,
        maxBuffer: MAX_LINUX_ARCHIVE_BYTES + 16 * 1024 * 1024,
    });
    if (result.error) {
        throw new Error(`Failed to start bzip2: ${result.error.message}`, {
            cause: result.error,
        });
    }
    if (result.status !== 0 || !Buffer.isBuffer(result.stdout)) {
        throw new Error('Linux tar.bz2 decompression failed');
    }
    return result.stdout;
}

export interface SingleEntryTarBzip2 {
    name: string;
    mode: number;
    data: Buffer;
}

export function inspectSingleEntryTarBzip2(archive: string): SingleEntryTarBzip2 {
    regular(archive, 'Linux tar.bz2 archive');
    const bytes = decompressBzip2(archive);
    let offset = 0;
    let executable = Buffer.alloc(0);
    for (const name of ['voboost-installer', ...LINUX_LICENSE_NAMES]) {
        const header = bytes.subarray(offset, offset + TAR_BLOCK_BYTES);
        if (header.length !== TAR_BLOCK_BYTES) throw new Error('Linux tar.bz2 entry is truncated');
        const size = tarOctal(header, 124, 12);
        if (size <= 0 || size > MAX_LINUX_ARCHIVE_BYTES)
            throw new Error('Linux tar.bz2 contract size differs');
        const dataEnd = offset + TAR_BLOCK_BYTES + size;
        const paddedEnd =
            offset + TAR_BLOCK_BYTES + Math.ceil(size / TAR_BLOCK_BYTES) * TAR_BLOCK_BYTES;
        const data = bytes.subarray(offset + TAR_BLOCK_BYTES, dataEnd);
        const canonical = tarEntry(name, data, name === 'voboost-installer' ? 0o755 : 0o644);
        if (data.length !== size || !canonical.equals(bytes.subarray(offset, paddedEnd))) {
            throw new Error('Linux tar.bz2 exact-entry contract differs');
        }
        if (name === 'voboost-installer') executable = Buffer.from(data);
        else if (
            sha256Slice(data) !== LICENSE_IDENTITIES[name as keyof typeof LICENSE_IDENTITIES]
        ) {
            throw new Error(`Linux tar.bz2 readable license identity differs: ${name}`);
        }
        offset = paddedEnd;
    }
    if (
        bytes.length !== offset + TAR_TRAILER_BYTES ||
        bytes.subarray(offset).some((byte) => byte !== 0)
    ) {
        throw new Error('Linux tar.bz2 exact trailer contract differs');
    }
    return { name: 'voboost-installer', mode: 0o100755, data: executable };
}

function linuxElf(executable: string): void {
    const metadata = regular(executable, 'Linux packaged executable');
    if ((metadata.mode & 0o111) === 0) {
        throw new Error('Linux packaged executable is not executable');
    }
    const descriptor = fs.openSync(
        executable,
        fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0)
    );
    try {
        const header = Buffer.alloc(20);
        if (
            fs.readSync(descriptor, header, 0, header.length, 0) !== header.length ||
            !header.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46])) ||
            header[4] !== 2 ||
            header[5] !== 1 ||
            header[6] !== 1 ||
            header.readUInt16LE(16) !== 3 ||
            header.readUInt16LE(18) !== 62
        ) {
            throw new Error('Linux packaged executable is not an x86-64 PIE ELF');
        }
    } finally {
        fs.closeSync(descriptor);
    }
}

function successful(result: ReturnType<ProcessRunner>, label: string): string {
    if (!result || result.status !== 0 || result.stderr !== '') {
        throw new Error(`${label} did not complete cleanly`);
    }
    return result.stdout;
}

export function buildLinuxReleaseTarBzip2(
    executable: string,
    output: string,
    runCommand: ProcessRunner = runProcess,
    archiveCommand: ProcessRunner = runProcess
): string {
    if (!path.isAbsolute(output) || fs.existsSync(output)) {
        throw new Error('Linux tar.bz2 output must be a new absolute path');
    }
    linuxElf(executable);
    const table = inspectExecutablePackage(executable);
    const names = table.entries.map((entry) => entry.name);
    if (
        names.some((name) =>
            [ADB_LICENSE_NAME, ...WINDOWS_ADB].includes(
                name as typeof ADB_LICENSE_NAME | (typeof WINDOWS_ADB)[number]
            )
        )
    ) {
        throw new Error('Linux packaged executable must not contain external ADB resources');
    }
    const manifestEntry = table.entries.find((entry) => entry.name === 'voboost.json');
    const signatureEntry = table.entries.find((entry) => entry.name === 'voboost.json.sig');
    if (!manifestEntry || !signatureEntry) {
        throw new Error('Linux packaged executable lacks the product manifest pair');
    }
    const manifestBytes = executableEntry(executable, manifestEntry, 4 * 1024 * 1024);
    const manifest = JSON.parse(manifestBytes.toString('utf8')) as ProductManifest;
    const expected = [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((artifact) => artifact.file),
    ].sort();
    if (
        `${JSON.stringify(manifest)}\n` !== manifestBytes.toString('utf8') ||
        manifest.schemaVersion !== 1 ||
        names.join('\n') !== expected.join('\n') ||
        path.basename(output) !== `voboost-installer-${manifest.releaseIdentity}.tar.bz2`
    ) {
        throw new Error('Linux packaged executable identity or output name differs');
    }
    const verification = successful(
        runCommand(executable, ['--verify-package']),
        'Linux packaged verification'
    );
    if (verification !== `${manifest.releaseIdentity}: exact offline closure verified\n`) {
        throw new Error('Linux packaged verification output differs');
    }
    const help = successful(runCommand(executable, ['--help']), 'Linux packaged help');
    for (const capability of [
        '--install',
        '--status',
        '--mode MODE',
        '--restore',
        '--logs DIRECTORY',
        '--uninstall',
        '--verify-package',
    ]) {
        if (!help.includes(capability)) {
            throw new Error(`Linux packaged CLI lacks capability ${capability}`);
        }
    }
    const temporary = fs.mkdtempSync(path.join(path.dirname(output), '.voboost-linux-archive-'));
    try {
        const tar = path.join(temporary, 'voboost-installer.tar');
        writeSingleEntryTar(executable, tar);
        archiveCommand('bzip2', ['-9', '--', tar]);
        const compressed = `${tar}.bz2`;
        regular(compressed, 'Linux tar.bz2 temporary');
        fs.copyFileSync(compressed, output, fs.constants.COPYFILE_EXCL);
        fs.chmodSync(output, 0o644);
        const archive = inspectSingleEntryTarBzip2(output);
        const executableBytes = fs.readFileSync(executable);
        if (
            archive.name !== 'voboost-installer' ||
            archive.mode !== 0o100755 ||
            !archive.data.equals(executableBytes) ||
            sha256Slice(archive.data) !== sha256(executable)
        ) {
            throw new Error('Linux tar.bz2 extracted executable differs');
        }
        return output;
    } catch (error) {
        fs.rmSync(output, { force: true });
        throw error;
    } finally {
        fs.rmSync(temporary, { recursive: true, force: true });
    }
}

export function stageMacPackage(options: {
    application: string;
    architecture?: MacArchitecture;
    closure: string;
    manifestPublicKey: string;
    output: string;
    runCommand?: ProcessRunner;
}): string {
    const manifest = verifyProductClosure(options.closure, options.manifestPublicKey);
    rejectMacSourcePayloads(options.application);
    rejectMacSourcePayloads(options.closure);
    const executable = path.join(options.application, 'Contents/MacOS/voboost-installer');
    const run = options.runCommand ?? runProcess;
    regular(executable, 'macOS executable');
    const inputArchitectures = requiredOutput(run('lipo', ['-archs', executable]), 'lipo')
        .split(/\s+/u)
        .sort()
        .join(' ');
    const expected = options.architecture ?? 'arm64 x86_64';
    if (
        inputArchitectures !== expected &&
        !(options.architecture && inputArchitectures === 'arm64 x86_64')
    ) {
        throw new Error(`macOS executable architecture differs: ${executable}`);
    }
    fs.mkdirSync(options.output, { recursive: false, mode: 0o755 });
    const applicationOutput = path.join(options.output, 'Voboost Installer.app');
    fs.cpSync(options.application, applicationOutput, {
        recursive: true,
        dereference: false,
        errorOnExist: true,
        force: false,
    });
    const stagedExecutable = path.join(applicationOutput, 'Contents/MacOS/voboost-installer');
    if (options.architecture && inputArchitectures === 'arm64 x86_64') {
        const thin = `${stagedExecutable}.thin`;
        const result = run('lipo', [
            stagedExecutable,
            '-thin',
            options.architecture,
            '-output',
            thin,
        ]);
        if (!result || result.status !== 0) throw new Error('macOS executable thinning failed');
        regular(thin, 'Thin macOS executable');
        fs.renameSync(thin, stagedExecutable);
    }
    requireMacArchitecture(stagedExecutable, run, options.architecture);
    const resources = path.join(applicationOutput, 'Contents/Resources');
    fs.rmSync(resources, { recursive: true, force: true });
    fs.mkdirSync(resources, { recursive: false });
    copyReadableLicenses(resources, MAC_LICENSE_NAMES);
    regular(MAC_ICON_SOURCE, 'Official macOS application icon');
    if (sha256(MAC_ICON_SOURCE) !== MAC_ICON_SHA256) {
        throw new Error('Official macOS icon differs from the pinned identity');
    }
    fs.copyFileSync(
        MAC_ICON_SOURCE,
        path.join(resources, MAC_ICON_NAME),
        fs.constants.COPYFILE_EXCL
    );
    for (const name of [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((artifact) => artifact.file),
    ]) {
        fs.copyFileSync(
            path.join(options.closure, name),
            path.join(resources, name),
            fs.constants.COPYFILE_EXCL
        );
    }
    setMacPackageModes(options.output, [
        'voboost.json',
        'voboost.json.sig',
        ...manifest.artifacts.map((artifact) => artifact.file),
    ]);
    fs.symlinkSync(
        'Voboost Installer.app/Contents/MacOS/voboost-installer',
        path.join(options.output, 'voboost-installer')
    );
    return options.output;
}

function main(arguments_: readonly string[]): void {
    const [command, ...values] = arguments_;
    if (command === 'inspect-executable' && values.length === 1) {
        process.stdout.write(
            `${JSON.stringify(inspectExecutablePackage(path.resolve(values[0])))}\n`
        );
        return;
    }
    if (
        command === 'build-executable' &&
        (values[0] === 'windows' || values[0] === 'linux') &&
        (values.length === 5 || values.length === 6)
    ) {
        buildExecutablePackage({
            target: values[0],
            executable: path.resolve(values[1]),
            closure: path.resolve(values[2]),
            manifestPublicKey: path.resolve(values[3]),
            output: path.resolve(values[4]),
            ...(values[5] ? { windowsAdbDirectory: path.resolve(values[5]) } : {}),
        });
        return;
    }
    if (command === 'linux-tar-bzip2' && values.length === 2) {
        buildLinuxReleaseTarBzip2(path.resolve(values[0]), path.resolve(values[1]));
        return;
    }
    if (command === 'stage-mac' && values.length === 4) {
        stageMacPackage({
            application: path.resolve(values[0]),
            closure: path.resolve(values[1]),
            manifestPublicKey: path.resolve(values[2]),
            output: path.resolve(values[3]),
        });
        return;
    }
    if (command === 'build-mac-dmg' && (values.length === 7 || values.length === 8)) {
        const architecture = values[7];
        if (architecture !== undefined && architecture !== 'arm64' && architecture !== 'x86_64') {
            throw new Error('Unsupported macOS package architecture');
        }
        buildMacDmg({
            application: path.resolve(values[0]),
            closure: path.resolve(values[1]),
            manifestPublicKey: path.resolve(values[2]),
            roleFixtureSignatures: [
                path.resolve(values[3]),
                path.resolve(values[4]),
                path.resolve(values[5]),
            ],
            output: path.resolve(values[6]),
            ...(architecture ? { architecture } : {}),
        });
        return;
    }
    throw new Error(
        'Usage: offline-package.ts inspect-executable <exe> | build-executable <windows|linux> <exe> <closure> <public-key> <output> [windows-adb-dir] | linux-tar-bzip2 <exe> <tar.bz2> | stage-mac <app> <closure> <public-key> <output> | build-mac-dmg <universal-app> <closure> <product-public-key> <product-fixture-signature> <restore-fixture-signature> <native-executable-fixture-signature> <output-dmg> [arm64|x86_64]'
    );
}

if (process.argv[1] && fileURLToPath(import.meta.url) === path.resolve(process.argv[1])) {
    main(process.argv.slice(2));
}
