// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from 'vitest';
import { getOs, parsePlatformOverride, platformInfoFromOverride } from '../src/services/platform';

describe('closed platform instruction contract', () => {
    afterEach(() => vi.unstubAllGlobals());

    it('maps every closed backend variant and rejects every unsupported value without fallback', () => {
        for (const [family, generation, hasUsbC] of [
            ['windows', 'old', false],
            ['windows', 'new', true],
            ['macos', 'old', false],
            ['macos', 'new', true],
            ['linux', 'old', false],
            ['linux', 'new', true],
        ] as const) {
            const override = parsePlatformOverride({ family, generation });
            expect(override).not.toBeNull();
            expect(platformInfoFromOverride(override!)).toEqual({ platform: family, hasUsbC });
        }

        for (const value of [
            undefined,
            'win-new',
            { family: 'windows' },
            { family: 'windows', generation: 'current' },
            { family: 'android', generation: 'new' },
            { family: 'windows', generation: 'new', extra: true },
        ]) {
            expect(() => parsePlatformOverride(value)).toThrow(/platform override/i);
        }

        vi.stubGlobal('navigator', { userAgent: 'UnsupportedOS/1.0' });
        expect(() => getOs()).toThrow('Unsupported host operating system');
    });
});
