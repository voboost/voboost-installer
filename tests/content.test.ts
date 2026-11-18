import { describe, expect, it } from 'vitest';
import { content, getConnectionStep1Content, getContent } from '../src/content';

describe('localized installer content', () => {
    it('provides every declared section in English and Russian', () => {
        for (const [key, localized] of Object.entries(content)) {
            expect(localized.en, `${key}.en`).toBeTruthy();
            expect(localized.ru, `${key}.ru`).toBeTruthy();
        }
    });

    it('falls back to English for an unsupported locale', () => {
        expect(getContent('welcome', 'de')).toBe(content.welcome.en);
        expect(getContent('welcome', 'ru')).toBe(content.welcome.ru);
    });

    it('keeps uninstall content separate from installation and reboot claims', () => {
        for (const language of ['en', 'ru'] as const) {
            expect(getContent('uninstall', language)).not.toBe(getContent('install', language));
            expect(getContent('uninstallComplete', language)).not.toBe(
                getContent('complete', language)
            );
            expect(getContent('uninstallComplete', language)).not.toMatch(
                /successfully installed|успешно установлен|reboot.*recommended/i
            );
        }
    });

    it.each([
        ['macos', true, content.connectionStep1MacNew.en],
        ['macos', false, content.connectionStep1MacOld.en],
        ['linux', true, content.connectionStep1LinuxNew.en],
        ['linux', false, content.connectionStep1LinuxOld.en],
        ['windows', true, content.connectionStep1WinNew.en],
        ['windows', false, content.connectionStep1WinOld.en],
    ])('selects %s USB-C=%s instructions', (platform, hasUsbC, expected) => {
        expect(getConnectionStep1Content(platform, hasUsbC, 'en')).toBe(expected);
    });

    it('rejects an unsupported platform instead of using Windows instructions', () => {
        expect(() => getConnectionStep1Content('android' as never, true, 'en')).toThrow(
            'Unsupported platform variant: android'
        );
    });
});
