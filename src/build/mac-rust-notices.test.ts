import test from 'node:test';
import assert from 'node:assert/strict';
import type { Component, SourceFile } from './mac-rust-notices.ts';
import { identityOf, render, sha256, verify, withCompaction } from './mac-rust-notices.ts';

/** Regression fixtures for whole-file notice deduplication and strict coverage.
 * Ported from scripts/test_mac_rust_notices.py. */

function setUp() {
    // The grant repeats, but the copyright and newlines belong to each file.
    const alpha = Buffer.from('Copyright Alpha\r\n\r\nPermission to copy.\r\n');
    const beta = Buffer.from('Copyright Beta\n\nPermission to copy.\n');
    const shared = Buffer.from('  Entire shared license\nwith a trailing blank line.\n\n');
    const component = (
        name: string,
        version: string,
        license: string,
        source: string,
        files: SourceFile[]
    ): Component => ({ name, version, license, source, files });
    const sourceFile = (file: string, source: string, body: Buffer): SourceFile => ({
        file,
        source,
        body,
    });
    const components: Component[] = [
        component('alpha', '1.0', 'MIT OR Apache-2.0', 'registry:alpha', [
            sourceFile('LICENSE-MIT', 'registry:alpha', alpha),
            sourceFile('LICENSE-APACHE', 'registry:alpha', shared),
        ]),
        component('beta', '2.0', 'MIT OR Apache-2.0', 'registry:beta', [
            sourceFile('LICENSE-MIT', 'registry:beta', beta),
            sourceFile('LICENSE-APACHE', 'registry:beta', shared),
        ]),
    ];
    return { alpha, beta, shared, components, data: render(components), component, sourceFile };
}

test('accepts exact whole bodies and keeps both attributions and alternatives', () => {
    const { alpha, beta, shared, components, data } = setUp();
    assert.deepEqual(verify(data, components), {
        components: 2,
        sourceFiles: 4,
        uniqueTexts: 3,
    });
    for (const body of [alpha, beta, shared]) {
        assert.equal(countOccurrence(data, body), 1);
    }
    assert.equal(countOccurrence(data, Buffer.from('"LICENSE-APACHE"')), 2);
    assert.equal(countOccurrence(data, Buffer.from('"LICENSE-MIT"')), 2);
    assert.ok(data.includes(Buffer.from('"name":"alpha","version":"1.0"')));
    assert.ok(data.includes(Buffer.from('"name":"beta","version":"2.0"')));
    assert.equal(render([...components].reverse()).equals(data), true);
    assert.deepEqual(
        [...components].map(identityOf).map((value) => JSON.stringify(value)),
        [
            '{"name":"alpha","version":"1.0","license":"MIT OR Apache-2.0","source":"registry:alpha"}',
            '{"name":"beta","version":"2.0","license":"MIT OR Apache-2.0","source":"registry:beta"}',
        ]
    );
});

function countOccurrence(haystack: Buffer, needle: Buffer): number {
    let count = 0;
    for (let index = 0; index <= haystack.length - needle.length; index++) {
        if (haystack.subarray(index, index + needle.length).equals(needle)) count++;
    }
    return count;
}

test('rejects tampered original body', () => {
    const { components, data } = setUp();
    assert.throws(() =>
        verify(
            Buffer.from(
                data.toString('binary').replace('Copyright Alpha', 'Copyright Gamma'),
                'binary'
            ),
            components
        )
    );
});

test('rejects missing body', () => {
    const { components, data } = setUp();
    assert.throws(() =>
        verify(data.subarray(0, data.indexOf(Buffer.from('=== TEXT T003'))), components)
    );
});

test('rejects missing source mapping', () => {
    const { components, data } = setUp();
    const marker = Buffer.from('{"file"');
    const at = data.indexOf(marker);
    const end = data.indexOf('\n', at);
    assert.throws(() =>
        verify(Buffer.concat([data.subarray(0, at), data.subarray(end + 1)]), components)
    );
});

test('rejects mapping to another existing body', () => {
    const { components, data } = setUp();
    assert.throws(() =>
        verify(
            Buffer.from(
                data.toString('binary').replace('"text":"T001"', '"text":"T002"'),
                'binary'
            ),
            components
        )
    );
});

test('rejects mapping to a missing body', () => {
    const { components, data } = setUp();
    assert.throws(() =>
        verify(
            Buffer.from(
                data.toString('binary').replace('"text":"T001"', '"text":"T999"'),
                'binary'
            ),
            components
        )
    );
});

test('rejects changed component attribution', () => {
    const { components, data } = setUp();
    assert.throws(() =>
        verify(
            Buffer.from(
                data.toString('binary').replace('"name":"alpha"', '"name":"gamma"'),
                'binary'
            ),
            components
        )
    );
});

test('rejects newline normalization even with a fresh text digest', () => {
    const { alpha, components, data } = setUp();
    const changed = Buffer.from(alpha.toString('binary').replace(/\r\n/g, '\n'), 'binary');
    const mutation = Buffer.from(
        data
            .toString('binary')
            .replace(alpha.toString('binary'), changed.toString('binary'))
            .replace(sha256(alpha), sha256(changed))
            .replace(`bytes=${alpha.length}`, `bytes=${changed.length}`),
        'binary'
    );
    assert.throws(() => verify(mutation, components));
});

test('rejects unmapped extra body', () => {
    const { components, data } = setUp();
    const extra = Buffer.from('An unrelated full text.\n');
    const mutation = Buffer.concat([
        data,
        Buffer.from(`=== TEXT T999 sha256=${sha256(extra)} bytes=${extra.length} ===\n`),
        extra,
        Buffer.from('\n=== END TEXT T999 ===\n\n'),
    ]);
    assert.throws(() => verify(mutation, components));
});

test('rejects duplicate mapping and empty original', () => {
    const { alpha, component, sourceFile } = setUp();
    assert.throws(() =>
        render([
            component('a', '1', 'MIT', 'a', [
                sourceFile('LICENSE', 'a', alpha),
                sourceFile('LICENSE', 'a', alpha),
            ]),
        ])
    );
    assert.throws(() =>
        render([component('a', '1', 'MIT', 'a', [sourceFile('LICENSE', 'a', Buffer.alloc(0))])])
    );
});

test('compaction provenance edit preserves unrelated bytes', () => {
    const original =
        '{\n    "other": {"keep": [1, 2]},\n    "macRust": {\n        "packages": [],\n        "missing": []\n    },\n    "tail": [3, 4]\n}\n';
    const changed = withCompaction(original, { uniqueTexts: 3 });
    assert.ok(changed.startsWith(original.split('    "macRust":')[0]));
    assert.ok(changed.endsWith(original.split('    },')[1] ?? ''));
    assert.ok(changed.includes('        "packages": [],\n        "missing": [],'));
    assert.equal(withCompaction(changed, { uniqueTexts: 3 }), changed);
    assert.ok(withCompaction(changed, { uniqueTexts: 4 }).includes('"uniqueTexts": 4'));
});
