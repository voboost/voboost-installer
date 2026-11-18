import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const POSIX_LAUNCHER = fileURLToPath(
    new URL('../../scripts/run-build-command.sh', import.meta.url)
);

export interface RunProcessOptions {
    cwd?: string;
    env?: NodeJS.ProcessEnv;
    inherit?: boolean;
}

export interface ProcessResult {
    status: number;
    stdout: string;
    stderr: string;
}

export type ProcessRunner = (
    command: string,
    args: readonly string[],
    options?: RunProcessOptions
) => ProcessResult | void;

export class ProcessExitError extends Error {
    readonly status: number | null;

    constructor(message: string, status: number | null) {
        super(message);
        this.status = status;
        this.name = 'ProcessExitError';
    }
}

export function runProcess(
    command: string,
    args: readonly string[],
    options: RunProcessOptions = {}
): ProcessResult {
    const spawnedCommand = process.platform === 'win32' ? command : POSIX_LAUNCHER;
    const spawnedArguments = process.platform === 'win32' ? [...args] : [command, ...args];
    const result = spawnSync(spawnedCommand, spawnedArguments, {
        cwd: options.cwd,
        env: options.env ?? process.env,
        encoding: 'utf8',
        shell: false,
        stdio: options.inherit ? 'inherit' : 'pipe',
    });

    if (result.error) {
        throw new Error(`Failed to start ${command}: ${result.error.message}`, {
            cause: result.error,
        });
    }

    const stdout = result.stdout ?? '';
    const stderr = result.stderr ?? '';
    if (
        process.platform !== 'win32' &&
        result.status === 127 &&
        stderr.startsWith('voboost build command not found: ')
    ) {
        throw new Error(`Failed to start ${command}: executable was not found`);
    }
    if (result.status !== 0) {
        const status = result.status === null ? 'unknown' : String(result.status);
        const signal = result.signal ? ` (signal ${result.signal})` : '';
        const output = `${stdout}${stderr}`.trim();
        throw new ProcessExitError(
            `${command} exited with status ${status}${signal}${output ? `:\n${output}` : ''}`,
            result.status
        );
    }

    return { status: result.status, stdout, stderr };
}
