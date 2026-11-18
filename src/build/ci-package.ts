import { execFileSync } from 'node:child_process';
import { existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { requireInstallerSources, snapshotInstallerSources } from './source-inputs.ts';

export type Platform = 'macos' | 'windows' | 'linux';
export interface Command {
    executable: string;
    arguments: string[];
    environment: NodeJS.ProcessEnv;
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const publicFiles = [
    'product.pem',
    'restore.pem',
    'native-executable.pem',
    'product.fixture.sig',
    'restore.fixture.sig',
    'native-executable.fixture.sig',
].sort();

export function packageCommands(
    platform: Platform,
    bundle: string,
    roots: string,
    output: string,
    work: string,
    environment: NodeJS.ProcessEnv
): Command[] {
    const target = environment.CARGO_TARGET_DIR ?? join(root, 'src-tauri/target');
    const fixtures = ['product', 'restore', 'native-executable'].map((role) =>
        join(roots, `${role}.fixture.sig`)
    );
    const env: NodeJS.ProcessEnv = {
        ...environment,
        RUSTUP_TOOLCHAIN: '1.98.0',
        TAURI_CONFIG: JSON.stringify({ bundle: { resources: [] } }),
        TMPDIR: join(work, 'temporary'),
        TMP: join(work, 'temporary'),
        TEMP: join(work, 'temporary'),
        CARGO_TARGET_DIR: target,
        RELEASE_CATALOG_PUBLIC_KEY: join(roots, 'product.pem'),
        RESTORE_PUBLIC_KEY: join(roots, 'restore.pem'),
        NATIVE_EXECUTABLE_PUBLIC_KEY: join(roots, 'native-executable.pem'),
        VOBOOST_OBSERVATION_DIRECTORY: join(bundle, 'inputs/observation'),
        VOBOOST_STAGED_RESOURCES_DIRECTORY: join(work, 'resources'),
        VOBOOST_TARGET_ARCHITECTURE: 'x64',
    };
    const command = (executable: string, arguments_: string[]): Command => ({
        executable,
        arguments: arguments_,
        environment: env,
    });
    const node = (script: string, arguments_: string[] = []): Command =>
        command(process.execPath, [join(root, script), ...arguments_]);
    const offline = (...arguments_: string[]): Command =>
        node('src/build/offline-package.ts', arguments_);
    const closure = join(bundle, 'closure');
    if (platform === 'macos') {
        env.VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM = env.RELEASE_CATALOG_PUBLIC_KEY;
        env.VOBOOST_RESTORE_PUBLIC_KEY_PEM = env.RESTORE_PUBLIC_KEY;
        env.VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_PEM = env.NATIVE_EXECUTABLE_PUBLIC_KEY;
        env.VOBOOST_PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE = fixtures[0];
        env.VOBOOST_RESTORE_ROLE_FIXTURE_SIGNATURE = fixtures[1];
        env.VOBOOST_NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE = fixtures[2];
        const app = join(work, 'universal/Voboost Installer.app');
        return [
            command('sh', [join(root, 'scripts/build-macos-universal-app.sh'), app]),
            ...(['arm64', 'x86_64'] as const).flatMap((architecture) => {
                const architectureOutput = output.endsWith('.dmg')
                    ? output.slice(0, -4) + `-${architecture}.dmg`
                    : output + `-${architecture}.dmg`;
                return [
                    offline(
                        'build-mac-dmg',
                        app,
                        closure,
                        join(roots, 'product.pem'),
                        ...fixtures,
                        architectureOutput,
                        architecture
                    ),
                    command('hdiutil', ['verify', architectureOutput]),
                ];
            }),
        ];
    }
    const linux = platform === 'linux';
    const binary = join(
        target,
        ...(linux ? ['x86_64-unknown-linux-gnu'] : []),
        'release',
        linux ? 'voboost-installer-cli' : 'voboost-installer.exe'
    );
    const cargo = [
        'build',
        '--release',
        '--locked',
        '--manifest-path',
        join(root, 'src-tauri/Cargo.toml'),
    ];
    if (linux)
        cargo.push(
            '--target',
            'x86_64-unknown-linux-gnu',
            '--no-default-features',
            '--features',
            'cli',
            '--bin',
            'voboost-installer-cli'
        );
    else cargo.push('--bin', 'voboost-installer');
    const packaged = linux ? join(work, 'voboost-installer') : output;
    return [
        ...(linux
            ? []
            : [
                  node('node_modules/vite/bin/vite.js', [
                      'build',
                      '--config',
                      join(root, 'config/vite.config.ts'),
                  ]),
              ]),
        node('src/build/run-build-resources.ts'),
        command('cargo', cargo),
        command(binary, ['--verify-embedded-role-roots', ...fixtures]),
        ...(linux ? [command('sh', [join(root, 'scripts/verify-linux-cli.sh'), binary])] : []),
        offline(
            'build-executable',
            platform,
            binary,
            closure,
            join(roots, 'product.pem'),
            packaged,
            ...(linux ? [] : [join(root, 'src-tauri/resources/adb/win')])
        ),
        offline('inspect-executable', packaged),
        command(packaged, ['--verify-package']),
        node('src/build/packaged-cli-contract.ts', [
            linux ? 'linux' : 'desktop',
            packaged,
            environment.VOBOOST_PRODUCT_VERSION!,
        ]),
        ...(linux ? [offline('linux-tar-bzip2', packaged, output)] : []),
    ];
}

// Run the guard around every command, including the host compiler and the
// final package writers. A changed input cannot become an accepted package.
export function runPackageCommands(
    commands: Command[],
    checkInputs: () => void,
    execute: (command: Command) => void = (step) => {
        execFileSync(step.executable, step.arguments, {
            cwd: root,
            env: step.environment,
            stdio: 'inherit',
        });
    }
): void {
    for (const step of commands) {
        checkInputs();
        execute(step);
        checkInputs();
    }
}

function packageInputBytes(bundle: string, roots: string): Array<{ path: string; bytes: Buffer }> {
    const inputs: Array<{ path: string; bytes: Buffer }> = [];
    const read = (directory: string): void => {
        for (const entry of readdirSync(directory).sort()) {
            const file = join(directory, entry),
                metadata = lstatSync(file);
            if (metadata.isSymbolicLink()) throw new Error('Package build input is a symlink');
            if (metadata.isDirectory()) read(file);
            else if (metadata.isFile()) inputs.push({ path: file, bytes: readFileSync(file) });
            else throw new Error('Package build input is not a regular file');
        }
    };
    for (const directory of [roots, join(bundle, 'closure'), join(bundle, 'inputs/observation')])
        read(directory);
    return inputs;
}

export function createPackageInputGuard(
    bundle: string,
    roots: string,
    installer = root
): () => void {
    const sources = snapshotInstallerSources(installer);
    const inputs = packageInputBytes(bundle, roots);
    return (): void => {
        const actual = packageInputBytes(bundle, roots);
        if (
            inputs.length !== actual.length ||
            inputs.some(
                (entry, index) =>
                    entry.path !== actual[index].path || !entry.bytes.equals(actual[index].bytes)
            )
        )
            throw new Error('Package build inputs changed');
        requireInstallerSources(sources, installer);
    };
}

export function packageCi(arguments_: string[]): void {
    const [platform, bundleInput, rootsInput, outputInput] = arguments_;
    if (arguments_.length !== 4 || !['macos', 'windows', 'linux'].includes(platform))
        throw new Error(
            'Usage: ci-package.ts <macos|windows|linux> <bundle-root> <public-inputs> <output>'
        );
    if ({ macos: 'darwin', windows: 'win32', linux: 'linux' }[platform] !== process.platform)
        throw new Error('Package platform differs from the build host');
    const [bundle, roots, output] = [bundleInput, rootsInput, outputInput].map((path) =>
        resolve(path)
    );
    if (process.env.VOBOOST_TEST_ROLE_ROOTS)
        throw new Error('Test role-root bypass is forbidden in CI packages');
    const version = process.env.VOBOOST_PRODUCT_VERSION;
    const manifest = JSON.parse(readFileSync(join(bundle, 'closure/voboost.json'), 'utf8'));
    const metadata = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
    if (!version || version !== metadata.version || version !== manifest.releaseIdentity)
        throw new Error('Product, closure and installer release identities differ');
    if (lstatSync(roots).isSymbolicLink())
        throw new Error('Public input directory must not be a symlink');
    if (readdirSync(roots).sort().join('\n') !== publicFiles.join('\n'))
        throw new Error(
            'Public inputs must contain exactly the three roots and signed role fixtures'
        );
    for (const file of publicFiles) {
        const stat = lstatSync(join(roots, file));
        if (!stat.isFile() || stat.isSymbolicLink() || stat.size === 0)
            throw new Error(`Unsafe public package input: ${file}`);
    }
    if (existsSync(output)) throw new Error('Package output already exists');
    if (platform === 'macos') {
        for (const architecture of ['arm64', 'x86_64']) {
            const file = output.endsWith('.dmg')
                ? output.slice(0, -4) + `-${architecture}.dmg`
                : output + `-${architecture}.dmg`;
            if (existsSync(file)) throw new Error('Architecture package output already exists');
        }
    }
    if (process.env.CARGO_TARGET_DIR && !isAbsolute(process.env.CARGO_TARGET_DIR))
        throw new Error('CARGO_TARGET_DIR must be absolute');
    const work = join(root, 'build', `ci-package-${platform}`);
    if (existsSync(work)) throw new Error('CI package staging already exists');
    for (const path of [bundle, roots, output]) {
        const within = relative(work, path);
        if (!within.startsWith('..') && !isAbsolute(within))
            throw new Error('Package inputs and output must be outside disposable CI staging');
    }
    const checkInputs = createPackageInputGuard(bundle, roots);
    mkdirSync(join(work, 'temporary'), { recursive: true });
    mkdirSync(dirname(output), { recursive: true });
    runPackageCommands(
        packageCommands(platform as Platform, bundle, roots, output, work, process.env),
        checkInputs
    );
    rmSync(work, { recursive: true, force: true });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url))
    packageCi(process.argv.slice(2));
