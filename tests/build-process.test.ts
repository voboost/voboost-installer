import { spawnSync } from 'node:child_process';
import { describe, expect, it } from 'vitest';
import { runProcess, ProcessExitError } from '../src/build/lib-process.ts';

describe('build process runner', () => {
    it('loads the actual packaging entry with Node strip-only TypeScript support', () => {
        const env = { ...process.env };
        delete env.NODE_OPTIONS;
        const result = spawnSync(
            process.execPath,
            [
                '--experimental-strip-types',
                '--input-type=module',
                '-e',
                "const { ProcessExitError } = await import('./src/build/lib-process.ts'); " +
                    "await import('./src/build/offline-package.ts'); " +
                    "const error = new ProcessExitError('busy', 16); " +
                    'if (error.status !== 16 || !(error instanceof Error)) process.exit(1);',
            ],
            { cwd: new URL('..', import.meta.url), env, encoding: 'utf8' }
        );
        expect(result.error).toBeUndefined();
        expect(result.stderr).not.toContain('ERR_UNSUPPORTED_TYPESCRIPT_SYNTAX');
        expect(result.status, result.stderr).toBe(0);
    });
    it('passes shell metacharacters as literal arguments', () => {
        const marker = '$(printf injected)';
        const result = runProcess(process.execPath, [
            '-e',
            'process.stdout.write(process.argv[1])',
            marker,
        ]);

        expect(result.stdout).toBe(marker);
    });

    it('reports a missing executable without masking the spawn error', () => {
        expect(() => runProcess('voboost-command-that-does-not-exist', [])).toThrow(
            /Failed to start voboost-command-that-does-not-exist/
        );
    });

    it('retains a typed exit status for bounded caller retries', () => {
        let failure: unknown;
        try {
            runProcess(process.execPath, ['-e', 'process.exit(16)']);
        } catch (error) {
            failure = error;
        }
        expect(failure).toBeInstanceOf(ProcessExitError);
        expect((failure as ProcessExitError).status).toBe(16);
    });

    it('reports status and stderr for a failed process', () => {
        expect(() =>
            runProcess(process.execPath, ['-e', "process.stderr.write('broken'); process.exit(7)"])
        ).toThrow(/exited with status 7[\s\S]*broken/);
    });
});
