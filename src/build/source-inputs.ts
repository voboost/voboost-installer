import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SOURCE_NAMES = ['inject', 'installer'] as const;
export const SOURCE_FILES = [
    'corresponding-source.tar.gz',
    'corresponding-source.json',
    'BUILD-MODIFIED.md',
] as const;
type Entry = {
    path: string;
    mode: number;
    kind: 'file' | 'symlink';
    size: number;
    sha256: string;
};
type Pin = { path: string; commit: string; included: boolean };
type SourceInputs = {
    repositories: {
        name: string;
        directory: string;
        head: string;
        pins: Pin[];
    }[];
    files: Entry[];
};
const hash = (bytes: Buffer | string): string => createHash('sha256').update(bytes).digest('hex');
const directory = (name: string): string => (name === 'product' ? 'voboost' : `voboost-${name}`);
const git = (root: string, args: string[]): Buffer =>
    execFileSync(
        process.env.VOBOOST_SOURCE_GIT ?? 'git',
        ['-c', 'core.fsmonitor=false', '-C', root, ...args],
        {
            maxBuffer: 64 * 1024 * 1024,
            env: { ...process.env, GIT_OPTIONAL_LOCKS: '0' },
        }
    );
const excluded =
    /^(?:build|dist|target|local-builds[^/]*)(?:\/|$)|(^|\/)(?:\.git|node_modules|target|\.gradle|\.local)(?:\/|$)|\.(?:qcow2?|img|jks|keystore|key|o|d)$/u;
function validPath(value: string): void {
    if (
        !value ||
        value.includes('\\') ||
        value.includes('\0') ||
        value.split('/').some((part) => !part || part === '.' || part === '..') ||
        path.isAbsolute(value)
    )
        throw new Error(`Unsafe source path: ${value}`);
}
function regular(file: string): Buffer {
    const stat = fs.lstatSync(file);
    if (!stat.isFile() || stat.isSymbolicLink())
        throw new Error(`Source input is not a regular file: ${file}`);
    return fs.readFileSync(file);
}
type SourceMode = 'exact-source' | 'local-working-tree';

// Record build inputs without copying their contents into a source delivery.
function readSourceInputs(
    roots: Record<string, string>,
    sourceMode: SourceMode,
    include: (name: string, relative: string) => boolean = () => true
): SourceInputs {
    const files: Entry[] = [],
        repositories: SourceInputs['repositories'] = [];
    const append = (name: string, bytes: Buffer, mode: number, link = ''): void => {
        files.push({
            path: name,
            mode,
            kind: link ? 'symlink' : 'file',
            size: bytes.length,
            sha256: hash(bytes),
        });
    };
    for (const name of SOURCE_NAMES) {
        const root = roots[name];
        if (root === undefined) continue;
        if (!root || !path.isAbsolute(root))
            throw new Error(`Missing absolute source root: ${name}`);
        const prefix = directory(name);
        const record = {
            name,
            directory: prefix,
            head: git(root, ['rev-parse', 'HEAD']).toString().trim(),
            pins: [] as Pin[],
        };
        const scan = (source: string, relative: string): void => {
            // Only a deletion observed by Git before enumeration may be omitted.
            // Later missing files still fail, and gitlinks keep their own strict gate.
            const deleted = new Set(
                sourceMode === 'local-working-tree'
                    ? git(source, ['ls-files', '--deleted', '-z'])
                          .toString()
                          .split('\0')
                          .filter(Boolean)
                    : []
            );
            const tracked = git(source, ['ls-files', '--stage', '-z'])
                .toString()
                .split('\0')
                .filter(Boolean);
            for (const line of tracked) {
                const match = /^(\d+) ([a-f0-9]{40}) 0\t(.+)$/u.exec(line);
                if (!match) throw new Error('Unmerged source index');
                const [, mode, commit, filename] = match;
                validPath(filename);
                const entry = `${relative}${filename}`;
                if (!include(name, entry)) continue;
                if (mode === '160000') {
                    const sub = path.join(source, filename);
                    const testOnly = /(?:^|\/)test\//u.test(entry);
                    const initialized = fs.existsSync(path.join(sub, '.git'));
                    record.pins.push({ path: entry, commit, included: initialized });
                    if (!initialized) {
                        if (!testOnly) throw new Error(`Missing production submodule: ${entry}`);
                        continue;
                    }
                    if (git(sub, ['rev-parse', 'HEAD']).toString().trim() !== commit)
                        throw new Error(`Source submodule pin differs: ${entry}`);
                    scan(sub, `${entry}/`);
                } else if (!deleted.has(filename))
                    add(
                        source,
                        filename,
                        entry,
                        mode === '100755' ? 0o755 : mode === '120000' ? 0o777 : 0o644
                    );
            }
            if (sourceMode === 'local-working-tree') {
                const untracked = git(source, ['ls-files', '--others', '--exclude-standard', '-z'])
                    .toString()
                    .split('\0')
                    .filter(Boolean);
                for (const filename of untracked) {
                    validPath(filename);
                    if (!include(name, relative + filename)) continue;
                    const metadata = fs.lstatSync(path.join(source, filename));
                    if (!metadata.isFile() && !metadata.isSymbolicLink())
                        throw new Error('Unsupported untracked source input: ' + filename);
                    add(
                        source,
                        filename,
                        relative + filename,
                        metadata.isSymbolicLink() ? 0o777 : metadata.mode & 0o111 ? 0o755 : 0o644
                    );
                }
            }
        };
        const add = (source: string, filename: string, relative: string, mode: number): void => {
            validPath(relative);
            if (excluded.test(relative)) return;
            // The documented armv7 Dobby fallback is a source build input, not a build output.
            if (
                /\.(?:a|so|apk|dex|zip)$/u.test(relative) &&
                relative !== 'prebuilt/armeabi-v7a/libdobby.a' &&
                relative !== 'gradle/wrapper/gradle-wrapper.jar'
            )
                return;
            const full = path.join(source, filename),
                metadata = fs.lstatSync(full);
            const target = `${prefix}/${relative}`;
            if (metadata.isSymbolicLink()) {
                const link = fs.readlinkSync(full);
                const resolved = path.posix.normalize(
                    path.posix.join(path.posix.dirname(target), link)
                );
                if (
                    path.isAbsolute(link) ||
                    resolved.startsWith('../') ||
                    !SOURCE_NAMES.some((item) => resolved.startsWith(`${directory(item)}/`))
                )
                    throw new Error(`Source symlink escapes archive: ${target}`);
                append(target, Buffer.from(link), 0o777, link);
            } else {
                const bytes = regular(full);
                if (
                    /^-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----\r?$/mu.test(
                        bytes.toString('utf8')
                    )
                )
                    throw new Error(`Private key in source input: ${target}`);
                append(target, bytes, mode);
            }
        };
        scan(root, '');
        repositories.push(record);
    }
    files.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
    return { files, repositories };
}

function requireSourceInputs(expected: SourceInputs, actual: SourceInputs): void {
    if (JSON.stringify(expected) !== JSON.stringify(actual))
        throw new Error('Installer source inputs changed');
}

// Cargo uses these sibling source crates on the host; other inject sources
// are not available in the sparse CI checkout and are not host build inputs.
const installerInput = (name: string, relative: string): boolean =>
    name === 'installer' ||
    (name === 'inject' &&
        (relative === 'Cargo.toml' ||
            ['common/contracts/', 'common/qconn/', 'contract/', 'shared/'].some((prefix) =>
                relative.startsWith(prefix)
            )));

export function snapshotInstallerSources(installer: string): SourceInputs {
    return readSourceInputs(
        { installer, inject: path.resolve(installer, '../voboost-inject') },
        'local-working-tree',
        installerInput
    );
}

export function requireInstallerSources(expected: SourceInputs, installer: string): void {
    requireSourceInputs(expected, snapshotInstallerSources(installer));
}

type InstallerBuildInputs = {
    sources: SourceInputs;
    inputs: Array<{ path: string; bytes: string }>;
};

// These are public role inputs and executable observation inputs only.
export function snapshotInstallerBuild(
    installer: string,
    environment: NodeJS.ProcessEnv
): InstallerBuildInputs {
    const files = [
        'VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM',
        'VOBOOST_RESTORE_PUBLIC_KEY_PEM',
        'VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_PEM',
        'VOBOOST_PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE',
        'VOBOOST_RESTORE_ROLE_FIXTURE_SIGNATURE',
        'VOBOOST_NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE',
    ].flatMap((name) => (environment[name] ? [environment[name]!] : []));
    const read = (root: string): void => {
        for (const name of fs.readdirSync(root).sort()) {
            const full = path.join(root, name),
                metadata = fs.lstatSync(full);
            if (metadata.isDirectory() && !metadata.isSymbolicLink()) read(full);
            else {
                regular(full);
                files.push(full);
            }
        }
    };
    if (environment.VOBOOST_OBSERVATION_DIRECTORY) read(environment.VOBOOST_OBSERVATION_DIRECTORY);
    return {
        sources: snapshotInstallerSources(installer),
        inputs: files.map((file) => ({
            path: file,
            bytes: regular(file).toString('base64'),
        })),
    };
}

export function requireInstallerBuild(
    expected: InstallerBuildInputs,
    installer: string,
    environment: NodeJS.ProcessEnv
): void {
    const actual = snapshotInstallerBuild(installer, environment);
    requireSourceInputs(expected.sources, actual.sources);
    if (JSON.stringify(expected.inputs) !== JSON.stringify(actual.inputs))
        throw new Error('Installer build inputs changed');
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const [command, root, snapshot] = process.argv.slice(2);
    if (command === 'snapshot-installer' && root && snapshot)
        fs.writeFileSync(
            snapshot,
            JSON.stringify(snapshotInstallerBuild(path.resolve(root), process.env)) + '\n',
            { flag: 'wx' }
        );
    else if (command === 'check-installer' && root && snapshot)
        requireInstallerBuild(
            JSON.parse(regular(snapshot).toString('utf8')),
            path.resolve(root),
            process.env
        );
    else
        throw new Error(
            'Usage: source-inputs.ts <snapshot-installer|check-installer> <installer-root> <snapshot.json>'
        );
}
