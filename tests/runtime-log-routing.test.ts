import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
const source = (name: string) =>
    readFileSync(new URL(`../src-tauri/src/${name}`, import.meta.url), 'utf8');

it('keeps runtime diagnostics in the owned sink while preserving data stdout', () => {
    for (const name of [
        'device_core.rs',
        'adb.rs',
        'licenses.rs',
        'lib.rs',
        'bin/voboost-installer-cli.rs',
        'commands/cli_runner.rs',
    ]) {
        expect(source(name), name).not.toContain('eprintln!');
        expect(source(name), name).not.toContain('eprint!');
    }
    expect(source('commands/observe.rs')).toContain('println!("{value}")');
    expect(source('runtime_log.rs')).toContain('std::io::stderr().lock()');
    expect(source('commands/install_preparation.rs')).toContain(
        'log("DEBUG", &format!("Install preparation receipt: {json}"))'
    );
    expect(source('commands/cli_runner.rs')).not.toContain('readiness check: attempt');
    expect(source('device_core.rs')).not.toContain('readiness check {}/{}');
});
