import assert from 'node:assert/strict';
import test from 'node:test';
import { verifyPackagedCli } from './packaged-cli-contract.ts';
const release = '1.0.0-beta1';
const help =
    '--install --restore --uninstall --status --mode --logs --verify-package --diagnostics --dry-run --update';
for (const platform of ['desktop', 'linux'] as const) {
    test(`${platform} command matrix requests no device operations`, () => {
        const actions: string[][] = [];
        verifyPackagedCli(platform, '/project/installer', release, (_exe, args) => {
            actions.push([...args]);
            if (args[0] === '--help') return { status: 0, stdout: help, stderr: '' };
            if (args[0] === '--verify-package')
                return {
                    status: 0,
                    stdout: `${release}: exact offline closure verified\n`,
                    stderr: '',
                };
            throw new Error(`Unsafe executable invocation: ${args.join(' ')}`);
        });
        assert.deepEqual(actions, [['--help'], ['--verify-package']]);
    });
    test(`${platform} rejects missing help capabilities`, () => {
        assert.throws(
            () =>
                verifyPackagedCli(platform, '/project/installer', release, () => ({
                    status: 0,
                    stdout: '--install',
                    stderr: '',
                })),
            /lacks/u
        );
    });
    test(`${platform} rejects failed package verification`, () => {
        assert.throws(
            () =>
                verifyPackagedCli(platform, '/project/installer', release, (_exe, args) => ({
                    status: 0,
                    stdout: args[0] === '--help' ? help : 'wrong',
                    stderr: '',
                })),
            /verification/u
        );
    });
}

test('shipping desktop help rejects test orchestration', () => {
    assert.throws(
        () =>
            verifyPackagedCli('desktop', '/project/installer', release, () => ({
                status: 0,
                stdout: `${help} --emulator-check`,
                stderr: '',
            })),
        /exposes test orchestration/u
    );
});
