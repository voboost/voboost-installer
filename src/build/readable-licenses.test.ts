import crypto from 'node:crypto';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {
    LICENSE_IDENTITIES,
    LICENSE_NAMES,
    LINUX_LICENSE_NAMES,
    MAC_LICENSE_NAMES,
    WINDOWS_LICENSE_NAMES,
    copyReadableLicenses,
    verifyReadableLicenses,
} from './readable-licenses.ts';
const scratch = path.resolve(import.meta.dirname, '../../build/license-tests');
fs.mkdirSync(scratch, { recursive: true });
for (const names of [LICENSE_NAMES, LINUX_LICENSE_NAMES, MAC_LICENSE_NAMES, WINDOWS_LICENSE_NAMES])
    test(`readable licenses ${names.length} preserve canonical own and original vendor bytes; missing/stale/symlink fail`, () => {
        const directory = fs.mkdtempSync(path.join(scratch, 'licenses-'));
        try {
            copyReadableLicenses(directory, names);
            for (const name of ['LICENSE', 'LICENSE.ru.md']) {
                assert.deepEqual(
                    fs.readFileSync(path.join(directory, name)),
                    fs.readFileSync(path.resolve(import.meta.dirname, '../../', name))
                );
            }
            verifyReadableLicenses(directory, names);
            assert.equal(fs.readdirSync(directory).length, names.length);
            for (const name of names) {
                const file = path.join(directory, name);
                const bytes = fs.readFileSync(file);
                fs.unlinkSync(file);
                assert.throws(() => verifyReadableLicenses(directory, names));
                fs.writeFileSync(file, Buffer.concat([bytes, Buffer.from('\nSTALE')]));
                assert.throws(() => verifyReadableLicenses(directory, names));
                fs.unlinkSync(file);
                fs.symlinkSync(
                    path.join(
                        directory,
                        names.find((other) => other !== name)!
                    ),
                    file
                );
                assert.throws(() => verifyReadableLicenses(directory, names));
                fs.unlinkSync(file);
                fs.writeFileSync(file, bytes);
            }
            verifyReadableLicenses(directory, names);
        } finally {
            fs.rmSync(directory, { recursive: true, force: true });
        }
    });

test('reviewed notices match the source lockfiles', () => {
    assert.equal(
        crypto
            .createHash('sha256')
            .update(
                fs.readFileSync(path.resolve(import.meta.dirname, '../../', 'package-lock.json'))
            )
            .digest('hex'),
        '98ce7b4169a00f767bfb7e83c2b78832f7d8f8764ffafdf839e797d3b501c7ab'
    );
    assert.equal(
        crypto
            .createHash('sha256')
            .update(
                fs.readFileSync(path.resolve(import.meta.dirname, '../../', 'src-tauri/Cargo.lock'))
            )
            .digest('hex'),
        '300d07f7ddd47e6f2c0e58134e24787c4054cea2bc8931fd5cac6eba57cea718'
    );
});

test('Rust package extraction uses the same reviewed notice identities as packaging', () => {
    const source = fs.readFileSync(
        path.resolve(import.meta.dirname, '../../src-tauri/src/product_core.rs'),
        'utf8'
    );
    for (const name of ['WINDOWS_READABLE_LICENSES', 'MAC_READABLE_LICENSES']) {
        const section = source.split(`pub const ${name}:`)[1]?.split('];')[0];
        assert.ok(section, `missing Rust inventory ${name}`);
        const entries = [...section.matchAll(/"([^"\n]+)"\s*,\s*"([a-f0-9]{64})"/gu)];
        const expectedNames = name.startsWith('WINDOWS')
            ? WINDOWS_LICENSE_NAMES
            : MAC_LICENSE_NAMES;
        assert.deepEqual(entries.map((entry) => entry[1]).sort(), [...expectedNames].sort());
        for (const [, file, digest] of entries) {
            assert.equal(digest, LICENSE_IDENTITIES[file as keyof typeof LICENSE_IDENTITIES], file);
        }
    }
});

test('macOS ships the exact linked native ADB notice without changing other platform inventories', () => {
    const name = 'installer-native-adb-NOTICES.txt';
    assert.ok(MAC_LICENSE_NAMES.includes(name));
    assert.ok(!WINDOWS_LICENSE_NAMES.includes(name));
    assert.ok(!LINUX_LICENSE_NAMES.includes(name));
    assert.deepEqual(
        fs.readFileSync(
            path.resolve(import.meta.dirname, '../../src-tauri/resources/licenses', name)
        ),
        fs.readFileSync(path.resolve(import.meta.dirname, '../../src-tauri/adb/NOTICES.txt'))
    );
});
