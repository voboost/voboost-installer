import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

describe('pinned universal macOS ADB source', () => {
    it('pins one exact binary, redistribution notice, and provenance gate', () => {
        const root = path.resolve(import.meta.dirname, '../src-tauri/resources/adb');
        const adb = fs.readFileSync(path.join(root, 'mac/adb'));
        const notice = fs.readFileSync(path.join(root, 'ADB-LICENSE.txt'));
        expect(crypto.createHash('sha256').update(adb).digest('hex')).toBe(
            'e50256fbd434d08f510d467ec36f6bdce4224d3b8fd82fe0e8dd73f4da33edcc'
        );
        expect(crypto.createHash('sha256').update(notice).digest('hex')).toBe(
            '619a0f10825d687640f4924a47286d2c285faa5339301cc92b9168ab334412ad'
        );
        expect(notice.toString('utf8')).toContain('Apache License');
        expect(fs.existsSync(path.join(root, 'mac/adb_arm'))).toBe(false);
        expect(fs.existsSync(path.join(root, 'mac/adb_x86'))).toBe(false);

        const gate = fs.readFileSync(
            path.resolve(import.meta.dirname, '../scripts/verify-macos-adb-source.sh'),
            'utf8'
        );
        for (const evidence of [
            'lipo -archs',
            'Version 35.0.1-11580240',
            'Identifier=adb-',
            'Signature=adhoc',
            'TeamIdentifier=not set',
            'codesign --verify --strict',
            'Apache License',
        ]) {
            expect(gate).toContain(evidence);
        }
    });
});
