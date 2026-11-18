import { afterEach, describe, expect, it, vi } from 'vitest';

const localeMock = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/plugin-os', () => ({ locale: localeMock }));

import { detectSystemLanguage } from '../src/services/locale';

describe('system language detection', () => {
    afterEach(() => {
        localeMock.mockReset();
        vi.unstubAllGlobals();
    });

    it('uses a Russian system locale', async () => {
        localeMock.mockResolvedValue('ru-RU');
        await expect(detectSystemLanguage()).resolves.toBe('ru');
    });

    it('defaults a non-Russian system locale to English', async () => {
        localeMock.mockResolvedValue('en-US');
        await expect(detectSystemLanguage()).resolves.toBe('en');
    });

    it('falls back to navigator language when the plugin fails', async () => {
        localeMock.mockRejectedValue(new Error('unavailable'));
        vi.stubGlobal('navigator', { language: '', languages: ['ru-RU'] });
        await expect(detectSystemLanguage()).resolves.toBe('ru');
    });

    it('defaults to English when neither source identifies Russian', async () => {
        localeMock.mockRejectedValue(new Error('unavailable'));
        vi.stubGlobal('navigator', { language: 'de-DE', languages: ['de-DE'] });
        await expect(detectSystemLanguage()).resolves.toBe('en');
    });
});
