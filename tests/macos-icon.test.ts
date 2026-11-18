import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

const root = path.resolve(import.meta.dirname, '..');
const icons = path.join(root, 'src-tauri/icons');

describe('native macOS application icon', () => {
    it('keeps the official SVG paths and one 1024-pixel ICNS representation', () => {
        const svg = fs.readFileSync(path.join(icons, 'icon.svg'), 'utf8').trim();
        expect(crypto.createHash('sha256').update(svg).digest('hex')).toBe(
            '9d670d953806fc2f747dd32396f049d94d73132f51b793cf6617497d418ee585'
        );
        const icon = fs.readFileSync(path.join(icons, 'icon.icns'));
        expect(icon.toString('ascii', 0, 4)).toBe('icns');
        expect(icon.readUInt32BE(4)).toBe(icon.length);
        const entries = new Set<string>();
        let offset = 8;
        while (offset < icon.length) {
            const length = icon.readUInt32BE(offset + 4);
            expect(length).toBeGreaterThan(8);
            expect(offset + length).toBeLessThanOrEqual(icon.length);
            entries.add(icon.toString('ascii', offset, offset + 4));
            offset += length;
        }
        expect(offset).toBe(icon.length);
        expect([...entries]).toEqual(['ic10']);
        const png = icon.subarray(16);
        expect(png.subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]));
        expect(png.toString('ascii', 12, 16)).toBe('IHDR');
        expect(png.readUInt32BE(16)).toBe(1024);
        expect(png.readUInt32BE(20)).toBe(1024);
    });

    it.skipIf(process.platform !== 'darwin')(
        'connects Info.plist to the exact packaged icon',
        () => {
            fs.mkdirSync(path.join(root, 'build'), { recursive: true });
            const directory = fs.mkdtempSync(path.join(root, 'build/macos-icon-test-'));
            try {
                const app = path.join(directory, 'Voboost Installer.app');
                fs.mkdirSync(path.join(app, 'Contents'), { recursive: true });
                const plist = path.join(app, 'Contents/Info.plist');
                execFileSync('plutil', ['-create', 'xml1', plist]);
                execFileSync('sh', [path.join(root, 'scripts/bundle-macos-icon.sh'), app]);
                expect(
                    execFileSync('plutil', ['-extract', 'CFBundleIconFile', 'raw', plist], {
                        encoding: 'utf8',
                    }).trim()
                ).toBe('icon.icns');
                expect(fs.readFileSync(path.join(app, 'Contents/Resources/icon.icns'))).toEqual(
                    fs.readFileSync(path.join(icons, 'icon.icns'))
                );
                const wrapper = fs.readFileSync(
                    path.join(root, 'scripts/build-macos-universal-app.sh'),
                    'utf8'
                );
                expect(wrapper).toContain('"$repository/scripts/bundle-macos-icon.sh" "$partial"');
            } finally {
                fs.rmSync(directory, { recursive: true, force: true });
            }
        }
    );
});
