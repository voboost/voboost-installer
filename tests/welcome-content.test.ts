import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

describe('Welcome cleanup promise', () => {
    it('links each language to its feature site', () => {
        expect(readFileSync(resolve('content/1-welcome-en.md'), 'utf8')).toContain(
            'Learn more on [en.voboost.ru/features](https://en.voboost.ru/features)'
        );
        expect(readFileSync(resolve('content/1-welcome-ru.md'), 'utf8')).toContain(
            '[voboost.ru/features](https://voboost.ru/features)'
        );
    });
    it.each(['en', 'ru'])(
        'names controlled uninstall without a factory-reset promise in %s',
        (lang) => {
            const content = readFileSync(resolve(`content/1-welcome-${lang}.md`), 'utf8');

            expect(content).toMatch(/remove|uninstall|удал/iu);
            expect(content).not.toMatch(/factory reset|заводск/iu);
        }
    );
});
