import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
describe('OEM compatibility rules', () => {
    it('retains the exact authoritative daemon resolver rules and property allowlists', () => {
        const upstream = readFileSync('../voboost-inject/daemon/src/profile.rs', 'utf8');
        const local = readFileSync(
            'src-tauri/src/commands/device_compatibility/rules.rs',
            'utf8'
        ).replaceAll('selection::', 'crate::selection::');
        const normalize = (text: string) => text.replace(/\s+/gu, '');
        const rules = upstream.slice(
            upstream.indexOf('fn unavailable<T>'),
            upstream.indexOf('/// Serialize the profile document')
        );
        const constants = upstream.slice(
            upstream.indexOf('const CHIP_PROPS:'),
            upstream.indexOf('/// Resolve the full profile')
        );
        expect(normalize(local)).toContain(normalize(rules));
        expect(normalize(local)).toContain(normalize(constants));
    });
});
