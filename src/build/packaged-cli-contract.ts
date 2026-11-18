import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

type Result = { status: number | null; stdout: string; stderr: string };
type Runner = (executable: string, args: readonly string[]) => Result;
const common = [
    '--install',
    '--restore',
    '--uninstall',
    '--status',
    '--mode',
    '--logs',
    '--verify-package',
];
export function verifyPackagedCli(
    platform: 'desktop' | 'linux',
    executable: string,
    release: string,
    run: Runner = (command, args) => {
        const result = spawnSync(command, args, {
            encoding: 'utf8',
            timeout: 30000,
            maxBuffer: 65536,
            windowsHide: true,
            env: { ...process.env, VOBOOST_LOG: 'error' },
        });
        if (result.error) throw result.error;
        return result;
    }
): void {
    if (!path.isAbsolute(executable) || !/^\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?$/u.test(release))
        throw new Error('Invalid packaged CLI inputs');
    const help = run(executable, ['--help']);
    if (help.status !== 0 || help.stderr !== '') throw new Error('Packaged CLI help failed');
    for (const flag of [
        ...common,
        ...(platform === 'desktop' ? ['--diagnostics', '--dry-run'] : ['--update']),
    ]) {
        if (!help.stdout.includes(flag)) throw new Error(`Packaged CLI help lacks ${flag}`);
    }
    for (const flag of [
        '--emulator-check',
        '--emulator-install-acceptance',
        '--emulator-cache-recovery-acceptance',
    ])
        if (help.stdout.includes(flag)) throw new Error('Packaged CLI exposes test orchestration');
    const verified = run(executable, ['--verify-package']);
    if (
        verified.status !== 0 ||
        verified.stderr !== '' ||
        verified.stdout !== `${release}: exact offline closure verified\n`
    )
        throw new Error('Packaged CLI verification differs');
    // Never probe mutating commands here: even parser/dry-run regressions must not contact a device.
    // Parser exclusivity and dry-run semantics remain entrypoint unit-test responsibilities.
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const [platform, executable, release] = process.argv.slice(2);
    if (
        (platform !== 'desktop' && platform !== 'linux') ||
        !executable ||
        !release ||
        process.argv.length !== 5
    )
        throw new Error(
            'Usage: packaged-cli-contract.ts desktop|linux /absolute/executable release'
        );
    verifyPackagedCli(platform, executable, release);
    console.log(`${platform} packaged CLI contract verified; no device operation requested`);
}
