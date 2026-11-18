import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { snapshotInstallerBuild, requireInstallerBuild } from '../src/build/source-inputs.ts';
import {
    createPackageInputGuard,
    runPackageCommands,
    type Command,
} from '../src/build/ci-package.ts';

const owned: string[] = [];
afterEach(() => {
    for (const root of owned.splice(0)) fs.rmSync(root, { recursive: true, force: true });
});
function fixture() {
    const build = path.join(import.meta.dirname, '../build');
    fs.mkdirSync(build, { recursive: true });
    const root = fs.mkdtempSync(path.join(build, 'source-build-guard-'));
    owned.push(root);
    const installer = path.join(root, 'installer'),
        inject = path.join(root, 'voboost-inject');
    const write = (file: string, text: string): void => {
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, text);
    };
    write(path.join(installer, 'docs-dev/build-modified.md'), 'Build with your own authority.\n');
    write(path.join(installer, 'source.rs'), 'source A\n');
    write(path.join(installer, '.gitignore'), 'build/\n');
    for (const relative of ['common/contracts', 'common/qconn', 'contract', 'shared'])
        write(path.join(inject, relative, 'source.rs'), 'shared source A\n');
    write(path.join(inject, 'Cargo.toml'), '[workspace.package]\nversion = "1.0.0"\n');
    for (const repository of [installer, inject]) {
        const git = (...args: string[]) =>
            execFileSync(process.env.VOBOOST_SOURCE_GIT ?? 'git', ['-C', repository, ...args]);
        git('init', '--quiet');
        git('add', '.');
        git(
            '-c',
            'user.name=Test',
            '-c',
            'user.email=test@localhost',
            'commit',
            '--quiet',
            '-m',
            'fixture'
        );
    }
    const bundle = path.join(root, 'bundle'),
        roots = path.join(root, 'public-inputs');
    write(path.join(bundle, 'closure/voboost.json'), '{"releaseIdentity":"1.0.0-beta1"}\n');
    write(path.join(bundle, 'inputs/observation/helper.dex'), 'observation bytes');
    write(path.join(roots, 'product.pem'), 'public role fixture');
    return { root, installer, inject, bundle, roots, write };
}
const steps: Command[] = ['host-build', 'package'].map((executable) => ({
    executable,
    arguments: [],
    environment: {},
}));

describe('source and build input binding', () => {
    it('accepts stable readonly sources and ordinary generated outputs', () => {
        const f = fixture();
        fs.chmodSync(path.join(f.installer, 'source.rs'), 0o444);
        const guard = createPackageInputGuard(f.bundle, f.roots, f.installer);
        const executed: string[] = [];
        runPackageCommands(steps, guard, (step) => {
            executed.push(step.executable);
            fs.readFileSync(path.join(f.installer, 'source.rs'));
            f.write(path.join(f.installer, 'build/generated'), 'ordinary output');
        });
        expect(executed).toEqual(['host-build', 'package']);
    });
    for (const relative of [
        'source.rs',
        'new.rs',
        '../voboost-inject/common/contracts/source.rs',
        '../voboost-inject/common/qconn/source.rs',
        '../voboost-inject/shared/source.rs',
        '../voboost-inject/contract/source.rs',
        '../voboost-inject/Cargo.toml',
    ])
        it(`refuses host-build source mutation: ${relative}`, () => {
            const f = fixture();
            const guard = createPackageInputGuard(f.bundle, f.roots, f.installer);
            const executed: string[] = [];
            expect(() =>
                runPackageCommands(steps, guard, (step) => {
                    executed.push(step.executable);
                    f.write(path.resolve(f.installer, relative), 'source B\n');
                })
            ).toThrow(/source inputs changed/u);
            expect(executed).toEqual(['host-build']);
        });
    for (const input of ['closure/voboost.json', 'inputs/observation/helper.dex'])
        it(`refuses changed immutable package input: ${input}`, () => {
            const f = fixture();
            const guard = createPackageInputGuard(f.bundle, f.roots, f.installer);
            expect(() =>
                runPackageCommands(steps, guard, () => {
                    fs.appendFileSync(path.join(f.bundle, input), 'changed');
                })
            ).toThrow(/build inputs changed/u);
        });
    it('rejects public role input changes during host build', () => {
        const f = fixture();
        const guard = createPackageInputGuard(f.bundle, f.roots, f.installer);
        expect(() =>
            runPackageCommands(steps, guard, () => {
                fs.appendFileSync(path.join(f.roots, 'product.pem'), 'changed');
            })
        ).toThrow(/build inputs changed/u);
    });
    it('guards the direct macOS build snapshot and public observation inputs', () => {
        const f = fixture();
        const environment = {
            VOBOOST_PRODUCT_MANIFEST_PUBLIC_KEY_PEM: path.join(f.roots, 'product.pem'),
            VOBOOST_OBSERVATION_DIRECTORY: path.join(f.bundle, 'inputs/observation'),
        };
        const snapshot = snapshotInstallerBuild(f.installer, environment);
        expect(() => requireInstallerBuild(snapshot, f.installer, environment)).not.toThrow();
        fs.appendFileSync(path.join(f.bundle, 'inputs/observation/helper.dex'), 'changed');
        expect(() => requireInstallerBuild(snapshot, f.installer, environment)).toThrow(
            /build inputs changed/u
        );
        f.write(path.join(f.installer, 'source.rs'), 'source B');
        expect(() => requireInstallerBuild(snapshot, f.installer, environment)).toThrow(
            /source inputs changed/u
        );
        const script = fs.readFileSync(
            path.join(import.meta.dirname, '../scripts/build-macos-universal-app.sh'),
            'utf8'
        );
        expect(script.indexOf('snapshot-installer')).toBeLessThan(
            script.indexOf('"$repository/node_modules/.bin/vite" build')
        );
        expect(script.indexOf('check-installer')).toBeGreaterThan(
            script.indexOf('--verify-embedded-role-roots')
        );
        expect(script.indexOf('check-installer')).toBeLessThan(
            script.indexOf('mv "$partial" "$output"')
        );
    });
});
