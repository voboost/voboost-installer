// @vitest-environment jsdom

import { existsSync, readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { JSDOM } from 'jsdom';
import { describe, expect, it, vi } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import { webLightTheme, webDarkTheme } from '@fluentui/react-components';
import { useDarkMode } from '../src/hooks/useDarkMode';
import { content, getConnectionStep1Content, getContent } from '../src/content';

const artwork = [
    {
        name: 'connection-step1-cable-a-a',
        width: 2172,
        height: 724,
        hashes: {
            light: '553ad6bf07d1ff4f27151dfd56dcd273096d828834c445fd71e89a7651e448ab',
            dark: '9d0985fc45824d70165f4b2dc9e7b344c464828c5e4851a3b4beef36b15a5441',
        },
    },
    {
        name: 'connection-step1-cable-a-a-and-c-a',
        width: 2172,
        height: 724,
        hashes: {
            light: '05729d8182ae5f467ba6ce026ad5d3d535b21166c5ccdef3ef55c0a82ad83c3d',
            dark: 'fcb31bb36aa1501f6c2e806afe1b5fc4cd926fa6ba05ead48cb5a4fc9c3dadb3',
        },
    },
    {
        name: 'connection-step1-cable-a-a-and-adapter',
        width: 2172,
        height: 724,
        hashes: {
            light: '8403ed55b5ae34c03ae071bbde53cecc1e925db71cfcbbaf979909aa068c2afe',
            dark: '608d5bc056875daaf364a17dcad901e961adbdc73378c6214e8a8b5ae49a0ea8',
        },
    },
    {
        name: 'connection-step2-free-a9',
        width: 1983,
        height: 450,
        hashes: {
            light: 'bc9666c57aeaa3aa822058d27825d43e1aeed1c442f85c9db00ad400871c6730',
            dark: '306d55c5d39db8dfb9743803595e82421330b8970a9a0d579d73d19e0270f677',
        },
    },
    {
        name: 'connection-step2-free-a11',
        width: 1983,
        height: 450,
        hashes: {
            light: '8f2b6f5087590f7687c2be2d558c63727effd2dec5513933d3e7d953581f6b13',
            dark: '5929a7c7810364c3f4eb7ea60a9e09a226cfe536551ff72f13d0f1c29ced3e94',
        },
    },
] as const;
const names = artwork.map(({ name }) => name);

function readWebp(name: string): Buffer {
    const bytes = readFileSync(`src/assets/images/${name}.webp`);
    expect(bytes.toString('ascii', 0, 4)).toBe('RIFF');
    expect(bytes.toString('ascii', 8, 12)).toBe('WEBP');
    expect(bytes.readUInt32LE(4) + 8).toBe(bytes.length);
    return bytes;
}

describe('connection illustrations', () => {
    it.each(artwork)(
        '$name keeps its original canvas in both opaque theme encodings',
        ({ name, width, height, hashes }) => {
            for (const [theme, hash] of Object.entries(hashes)) {
                const bytes = readWebp(name + '-' + theme);
                expect(bytes.toString('ascii', 12, 16)).toBe('VP8 ');
                expect(bytes.subarray(23, 26).toString('hex')).toBe('9d012a');
                expect(bytes.readUInt16LE(26) & 0x3fff).toBe(width);
                expect(bytes.readUInt16LE(28) & 0x3fff).toBe(height);
                expect(createHash('sha256').update(bytes).digest('hex')).toBe(hash);
            }
            const original = readFileSync('src/assets/images/' + name + '.png');
            expect(original.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a');
            expect(original.toString('ascii', 12, 16)).toBe('IHDR');
            expect(original.readUInt32BE(16)).toBe(width);
            expect(original.readUInt32BE(20)).toBe(height);
            expect(existsSync('src/assets/images/' + name + '.webp')).toBe(false);
        }
    );

    it('keeps each platform and locale on its corresponding packaged illustration', () => {
        for (const language of ['en', 'ru']) {
            for (const platform of ['windows', 'linux', 'macos'] as const) {
                for (const hasUsbC of [false, true]) {
                    const html = getConnectionStep1Content(platform, hasUsbC, language);
                    const stem = !hasUsbC ? names[0] : platform === 'macos' ? names[2] : names[1];
                    expect(html).toContain(stem);
                    expect(html).toContain('.webp');
                    expect(html).toMatch(/<img[^>]+alt="[^"]+"/);
                    expect(html).toContain('<h1>');
                }
            }
            const ports = new JSDOM(getContent('connectionStep2', language)).window.document;
            const figures = [...ports.querySelectorAll('.connection-ports figure')];
            expect(figures).toHaveLength(2);
            figures.forEach((figure, index) => {
                const image = figure.querySelector('img')!;
                expect(image.getAttribute('src')).toContain(names[3 + index]);
                expect(image.getAttribute('src')).not.toMatch(/^https?:|^data:/);
                expect(image.getAttribute('alt')).toBeTruthy();
                expect(figure.querySelector('figcaption')?.textContent).toContain(
                    index === 0 ? '2021–2023' : '2024–2025'
                );
            });
            expect(getContent('connectionStep3', language)).toContain(
                'connection-step3-system-light'
            );
        }
        expect(content.connectionStep1WinNew.en).toContain(names[1]);
    });
    it.each(['en', 'ru'])(
        'selects actual A9 screenshots for both system themes in %s',
        (language) => {
            const document = new JSDOM(getContent('connectionStep3', language)).window.document;
            const picture = document.querySelector('picture.connection-system')!;
            expect(picture).not.toBeNull();
            const source = picture.querySelector('source')!;
            expect(source.getAttribute('media')).toBe('(prefers-color-scheme: dark)');
            expect(source.getAttribute('srcset')).toContain('connection-step3-system-dark');
            const fallback = picture.querySelector('img')!;
            expect(fallback.getAttribute('src')).toContain('connection-step3-system-light');
            expect(fallback.getAttribute('alt')).toBeTruthy();
            expect(fallback.getAttribute('src')).not.toContain('data:');
        }
    );

    it('packages the reviewed lossy encodings of the genuine A9 version captures', () => {
        // Editable source PNGs remain in the repository; runtime content uses
        // these reviewed WebP encodings and never imports the PNG originals.
        const hashes: Record<string, string> = {
            light: '73bebc467e6a57f49ad346a9a55ee6f7838c0d6667ae52d6123321f97d748fbe',
            dark: 'bc553023ff4720bb0aeb425044e4d170c485d3f1213cdd9580f539803fc1fc65',
        };
        for (const [theme, hash] of Object.entries(hashes)) {
            const original = readFileSync(
                'src/assets/images/connection-step3-system-' + theme + '.png'
            );
            expect(original.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a');
            expect(original.readUInt32BE(16)).toBe(1364);
            expect(original.readUInt32BE(20)).toBe(220);
            const bytes = readWebp(`connection-step3-system-${theme}`);
            expect(createHash('sha256').update(bytes).digest('hex')).toBe(hash);
            expect(bytes.toString('ascii', 12, 16)).toBe('VP8 ');
            expect(bytes.subarray(23, 26).toString('hex')).toBe('9d012a');
            expect(bytes.readUInt16LE(26) & 0x3fff).toBe(1364);
            expect(bytes.readUInt16LE(28) & 0x3fff).toBe(220);
        }
    });

    it('resolves every image to WebP without shipping the unused public PNG', () => {
        expect(existsSync('src/public/connection-step3-system.png')).toBe(false);
        const imports = readFileSync('src/content/index.ts', 'utf8');
        expect(imports).not.toMatch(/from ['"][^'"]+\.png(?:\?[^'"]*)?['"]/);
        for (const localized of Object.values(content)) {
            for (const html of Object.values(localized)) {
                const document = new JSDOM(html).window.document;
                for (const image of document.querySelectorAll('img, source')) {
                    const source = image.getAttribute('src') ?? image.getAttribute('srcset');
                    expect(source).toMatch(/\.webp(?:\?|$)/);
                    expect(source).not.toMatch(/^https?:|^data:/);
                    if (image.tagName === 'SOURCE') {
                        expect(image.getAttribute('media')).toBe('(prefers-color-scheme: dark)');
                        expect(source).toContain('-dark.webp');
                    } else {
                        expect(source).toContain('-light.webp');
                        expect(image.parentElement?.tagName).toBe('PICTURE');
                    }
                }
            }
        }
    });
    it('matches opaque backgrounds to the app theme and OS preference changes', () => {
        expect(webLightTheme.colorNeutralBackground1).toBe('#ffffff');
        expect(webDarkTheme.colorNeutralBackground1).toBe('#292929');
        let changed: ((event: MediaQueryListEvent) => void) | undefined;
        const remove = vi.fn();
        const media = vi.spyOn(window, 'matchMedia').mockImplementation(
            (query) =>
                ({
                    matches: false,
                    media: query,
                    addEventListener: (
                        _type: string,
                        listener: EventListenerOrEventListenerObject
                    ) => {
                        changed = listener as (event: MediaQueryListEvent) => void;
                    },
                    removeEventListener: remove,
                }) as MediaQueryList
        );
        try {
            const hook = renderHook(useDarkMode);
            expect(media).toHaveBeenCalledWith('(prefers-color-scheme: dark)');
            expect(hook.result.current).toBe(false);
            act(() => changed?.({ matches: true } as MediaQueryListEvent));
            expect(hook.result.current).toBe(true);
            act(() => changed?.({ matches: false } as MediaQueryListEvent));
            expect(hook.result.current).toBe(false);
            hook.unmount();
            expect(remove).toHaveBeenCalledWith('change', changed);
        } finally {
            media.mockRestore();
        }
    });
});
