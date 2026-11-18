import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

const repositoryRoot = path.resolve(import.meta.dirname, '..');
const specsRoot = path.join(repositoryRoot, 'openspec/specs');

function filesBelow(directory: string, extension: string): string[] {
    return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
        const entryPath = path.join(directory, entry.name);
        if (entry.isDirectory()) return filesBelow(entryPath, extension);
        return entry.isFile() && entry.name.endsWith(extension) ? [entryPath] : [];
    });
}

function nodeBuildTestSource(command: string, root: string): string | null {
    const match = /^node --test (src\/build\/[a-z0-9]+(?:-[a-z0-9]+)*\.test\.ts)$/u.exec(command);
    if (!match) return null;
    const target = path.join(root, match[1]);
    if (!fs.existsSync(target) || !fs.lstatSync(target).isFile()) return null;
    const realRoot = fs.realpathSync(root);
    const realTarget = fs.realpathSync(target);
    if (realTarget !== path.join(realRoot, match[1])) return null;
    const source = fs.readFileSync(realTarget, 'utf8');
    if (!source.includes("from 'node:test'") || !/\btest\(/u.test(source)) return null;
    return source;
}

function nativeAdbCase(command: string, root: string): string | null {
    const match =
        /^node scripts\/test-adb-loopback\.mjs --case ([a-z][a-z0-9]*(?:-[a-z0-9]+)*)$/u.exec(
            command
        );
    if (!match) return null;
    const targets = ['scripts/test-adb-loopback.mjs', 'src-tauri/adb/tests/loopback.cpp'];
    const sources = targets.map((relative) => {
        const file = path.join(root, relative);
        if (
            !fs.existsSync(file) ||
            !fs.lstatSync(file).isFile() ||
            fs.realpathSync(file) !== path.join(fs.realpathSync(root), relative)
        )
            return null;
        return fs.readFileSync(file, 'utf8');
    });
    if (sources.some((source) => source === null)) return null;
    return sources[0]!.includes("'" + match[1] + "'") &&
        sources[0]!.includes('names.includes(args[1])') &&
        (sources[1]!.includes('"' + match[1] + '"') ||
            (match[1].startsWith('shutdown-') &&
                sources[1]!.includes('name.starts_with("shutdown-")')))
        ? match[1]
        : null;
}

function hasSelectableVitestTitle(source: string, selector: string): boolean {
    if (selector.includes('%s')) return false;
    if (source.includes(`'${selector}'`) || source.includes(`"${selector}"`)) return true;
    const tables = source.matchAll(/it\.each\(\[([\s\S]*?)\](?: as const)?\)\(\s*'([^']+)'/gu);
    for (const table of tables) {
        if (!/^\s*(?:'[^']+'\s*,?\s*)+$/u.test(table[1])) continue;
        for (const value of table[1].matchAll(/'([^']+)'/gu)) {
            if (table[2].replace('%s', value[1]) === selector) return true;
        }
    }
    return false;
}

const rustSources = filesBelow(path.join(repositoryRoot, 'src-tauri/src'), '.rs').map((file) =>
    fs.readFileSync(file, 'utf8')
);

describe('OpenSpec executable evidence', () => {
    it('selects one existing native ADB host case without command expansion', () => {
        expect(
            nativeAdbCase('node scripts/test-adb-loopback.mjs --case abi-selection', repositoryRoot)
        ).toBe('abi-selection');
        for (const command of [
            'node scripts/test-adb-loopback.mjs',
            'node scripts/test-adb-loopback.mjs --case missing-case',
            'node scripts/test-adb-loopback.mjs --case abi-selection; echo unsafe',
            'node scripts/test-adb-loopback.mjs --case abi-selection --case shell-stream',
            'node scripts/../scripts/test-adb-loopback.mjs --case abi-selection',
        ])
            expect(nativeAdbCase(command, repositoryRoot), command).toBeNull();
    });

    it('requires rendered names for literal string parameter tables', () => {
        const source = "it.each(['arm64', 'x86_64'] as const)('stages only %s', () => {});";
        expect(hasSelectableVitestTitle(source, 'stages only arm64')).toBe(true);
        expect(hasSelectableVitestTitle(source, 'stages only x86_64')).toBe(true);
        expect(hasSelectableVitestTitle(source, 'stages only %s')).toBe(false);
        expect(hasSelectableVitestTitle(source, 'stages only riscv64')).toBe(false);
        expect(hasSelectableVitestTitle(source, 'stages only .*')).toBe(false);
    });

    it('accepts only an existing repository-owned Node build test', () => {
        expect(
            nodeBuildTestSource(
                'node --test src/build/packaged-cli-contract.test.ts',
                repositoryRoot
            )
        ).toContain("from 'node:test'");
        for (const command of [
            'node --test src/build/missing-evidence-gate.test.ts',
            'node --test src/build/packaged-cli-contract.ts',
            'node --test src/build/../packaged-cli-contract.test.ts',
            'node --test /src/build/packaged-cli-contract.test.ts',
            'node --test src/build/packaged-cli-contract.test.ts; echo unsafe',
            'node --test src/build/packaged-cli-contract.test.ts --eval unsafe',
            'node --test src/build/*.test.ts',
            'node --test src/build/packaged-cli-contract.test.ts src/build/other.test.ts',
        ])
            expect(nodeBuildTestSource(command, repositoryRoot), command).toBeNull();
    });

    it('rejects linked escape paths and files without Node tests', () => {
        const fixture = fs.mkdtempSync(path.join(repositoryRoot, '.evidence-node-gate-'));
        const target = path.join(fixture, 'src/build');
        try {
            fs.mkdirSync(path.dirname(target), { recursive: true });
            fs.symlinkSync(path.join(repositoryRoot, 'src/build'), target, 'dir');
            expect(
                nodeBuildTestSource('node --test src/build/packaged-cli-contract.test.ts', fixture)
            ).toBeNull();
            fs.unlinkSync(target);
            fs.mkdirSync(target);
            fs.writeFileSync(path.join(target, 'not-node.test.ts'), 'test("other", () => {});');
            fs.writeFileSync(
                path.join(target, 'empty-node.test.ts'),
                "import test from 'node:test';"
            );
            for (const name of ['not-node', 'empty-node']) {
                expect(
                    nodeBuildTestSource(`node --test src/build/${name}.test.ts`, fixture)
                ).toBeNull();
            }
        } finally {
            fs.rmSync(fixture, { recursive: true, force: true });
        }
    });

    it('binds every Gate to one existing exact test command and contract', () => {
        const specs = filesBelow(specsRoot, 'spec.md');
        expect(specs.length).toBeGreaterThan(0);

        for (const spec of specs) {
            const text = fs.readFileSync(spec, 'utf8');
            const gates = [...text.matchAll(/^# Gate: (.+)$/gmu)];
            for (const gate of gates) {
                const command = gate[1];
                const nextEvidence = text.slice(gate.index! + gate[0].length).search(/^# /mu);
                const section =
                    nextEvidence < 0
                        ? text.slice(gate.index! + gate[0].length)
                        : text.slice(
                              gate.index! + gate[0].length,
                              gate.index! + gate[0].length + nextEvidence
                          );
                expect(section, `${spec}: ${command}`).toMatch(/\nGate contract:/u);

                const vitest = /^npm test -- --run ([^ ]+) -t "([^"]+)"$/u.exec(command);
                if (vitest) {
                    const testPath = path.join(repositoryRoot, vitest[1]);
                    expect(fs.existsSync(testPath), `${spec}: ${vitest[1]}`).toBe(true);
                    const test = fs.readFileSync(testPath, 'utf8');
                    expect(hasSelectableVitestTitle(test, vitest[2]), `${spec}: ${vitest[2]}`).toBe(
                        true
                    );
                    continue;
                }

                const nodeGate =
                    /^node --test --test-name-pattern='\^([A-Za-z0-9 ]+)\$' (observation\/[A-Za-z0-9-]+\.test\.ts)$/u;
                for (const hostile of [
                    "node --test --test-name-pattern='.*' observation/build.test.ts",
                    "node --test --test-name-pattern='^known$' observation/../build.test.ts",
                    "node --test --test-name-pattern='^known$' observation/build.test.ts; echo unsafe",
                ])
                    expect(nodeGate.test(hostile)).toBe(false);
                const node = nodeGate.exec(command);
                if (node) {
                    const source = fs.readFileSync(path.join(repositoryRoot, node[2]), 'utf8');
                    expect(source, `${spec}: ${node[2]}`).toContain("from 'node:test'");
                    expect(source, `${spec}: ${node[1]}`).toContain(`test('${node[1]}',`);
                    continue;
                }

                if (command === 'npm run test:observation') {
                    const targets = [
                        'observation/build.test.ts',
                        'observation/coordinator.test.ts',
                        'observation/sdk.test.ts',
                    ];
                    const manifest = JSON.parse(
                        fs.readFileSync(path.join(repositoryRoot, 'package.json'), 'utf8')
                    );
                    expect(manifest.scripts['test:observation']).toBe(
                        `node --test ${targets.join(' ')}`
                    );
                    for (const target of targets) {
                        const source = fs.readFileSync(path.join(repositoryRoot, target), 'utf8');
                        expect(source).toContain("from 'node:test'");
                        expect(source).toMatch(/\btest\(/u);
                    }
                    continue;
                }

                if (nodeBuildTestSource(command, repositoryRoot) !== null) continue;
                if (nativeAdbCase(command, repositoryRoot) !== null) continue;

                const rust =
                    /^npm run test:rust -- (?:--features gui-test )?([A-Za-z0-9_:]+) -- --exact(?: --ignored)?$/u.exec(
                        command
                    );
                expect(rust, `${spec}: unsupported Gate command ${command}`).not.toBeNull();
                const testName = rust![1].split('::').at(-1)!;
                expect(
                    rustSources.some((source) =>
                        new RegExp(`\\bfn\\s+${testName}\\s*\\(`, 'u').test(source)
                    ),
                    `${spec}: ${rust![1]}`
                ).toBe(true);
            }
        }
    });
});
