import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

function readRepositoryFile(path: string): string {
    return readFileSync(resolve(process.cwd(), path), 'utf8');
}

describe('MIT distribution notices', () => {
    it('delivers canonical MIT bytes in both locales without commercial restrictions', () => {
        const english = readRepositoryFile('LICENSE');
        const russian = readRepositoryFile('LICENSE.ru.md');
        expect(english).toMatch(/^MIT License\n/u);
        expect(english).toContain('Copyright (c) 2025–2026 Voboost Team');
        expect(english).toContain('sublicense, and/or sell');
        expect(english).toContain('THE SOFTWARE IS PROVIDED "AS IS"');
        expect(russian).toContain('Справочный перевод');
        expect(russian).toContain('продавать копии');
        expect(`${english}\n${russian}`).not.toMatch(
            /noncommercial|некоммерческ|commercial license|коммерческ[а-я]+ лицензи|patent license|патентная лицензия|Russian.*binding|юридически приоритет/isu
        );
        expect(readRepositoryFile('content/2-eula-license-en.md')).toBe(english);
        expect(readRepositoryFile('content/2-eula-license-ru.md')).toBe(russian);
        for (const repository of [
            'voboost',
            'voboost-app',
            'voboost-agents',
            'voboost-inject',
            'voboost-installer',
            'voboost-codestyle',
        ]) {
            for (const [file, text] of [
                ['LICENSE', english],
                ['LICENSE.ru.md', russian],
            ]) {
                const path = resolve(process.cwd(), '..', repository, file);
                if (existsSync(path)) expect(readFileSync(path, 'utf8')).toBe(text);
            }
        }
    });

    it('explains MIT permissions without adding owner declarations or installation terms', () => {
        for (const locale of ['en', 'ru']) {
            const summary = readRepositoryFile(`content/2-eula-summary-${locale}.md`);
            const title = readRepositoryFile(`content/2-eula-title-${locale}.md`);
            expect(summary).toContain('MIT');
            expect(summary).toMatch(/paid installation|платной установки/iu);
            expect(summary).toMatch(/Third-party components|Сторонние компоненты/iu);
            expect(summary).toMatch(/reference translation|справочный перевод/iu);
            expect(`${title}\n${summary}`).not.toMatch(
                /owner|consent|authoriz|собственник|согласи|разрешени|root|SELinux|Enforcing|Permissive|read-only|перезагруз|reboot/iu
            );
            expect(summary).not.toMatch(
                /noncommercial|некоммерческ|separate commercial license|отдельной коммерческой лицензии/iu
            );
        }
    });

    it.each([
        [
            'en',
            '# Installing Voboost',
            'Installation is in progress. Do not disconnect the cable or turn off the vehicle until it finishes.',
        ],
        [
            'ru',
            '# Установка Voboost',
            'Выполняется установка. Не отключайте кабель и не выключайте автомобиль до завершения процесса.',
        ],
    ])(
        'keeps only the installation instruction in %s progress copy',
        (locale, title, instruction) => {
            const progress = readRepositoryFile(`content/5-install-${locale}.md`);
            expect(progress.trim()).toBe(`${title}\n\n${instruction}`);
        }
    );

    it('provides aligned acknowledgement, connection, and progress labels', () => {
        const english = JSON.parse(readRepositoryFile('src/i18n/en.json'));
        const russian = JSON.parse(readRepositoryFile('src/i18n/ru.json'));
        expect(english.install.stages).toBe('Installation progress');
        expect(russian.install.stages).toBe('Ход установки');
        for (const key of ['searching', 'connected', 'unauthorized', 'error']) {
            expect(english.connection[key]).toBeTruthy();
            expect(russian.connection[key]).toMatch(/[А-Яа-яЁё]/u);
        }
        expect(english.logs).not.toHaveProperty('details');
        expect(russian.logs).not.toHaveProperty('details');
    });

    it('preserves upstream nested notices and both full GNU license texts', () => {
        const notices = readRepositoryFile(
            'src-tauri/resources/licenses/native-runtime-NOTICES.txt'
        );
        for (const phrase of [
            'GNU GENERAL PUBLIC LICENSE',
            'GNU AFFERO GENERAL PUBLIC LICENSE',
            'dex_builder',
            'parallel_hashmap',
            'Copyright (C) 2021 LSPosed',
            'Copyright (c) 2019, Gregory Popovitch',
            'Copyright 2018 The Abseil Authors.',
            'relicensed to LGPLv3',
            '9d202f44c90489ef4759328a3f55a56effdc9105',
            'Stale AGPL source headers',
            'TweetNaCl version 20140427',
            'public-domain C library',
            '43f29ad721d9927b747b0100ab4160c119e7bb180c7c98a66e4bf79d31244287',
        ])
            expect(notices).toContain(phrase);
        expect(notices).not.toContain('conflicting upstream declarations');
        const provenance = JSON.parse(readRepositoryFile('src/build/license-provenance.json'));
        expect(provenance.nativeNestedSources.dexBuilderRelicensing.ancestorOfPinnedRevision).toBe(
            true
        );
        expect(provenance.nativeNestedSources.dexBuilderRelicensing.rootLicenseUnchanged).toBe(
            true
        );
        expect(provenance.nativeNestedSources.tweetNaCl.headerExactMatch).toBe(true);
    });

    it('does not retain an unused second EULA source', () => {
        expect(() => readRepositoryFile('config/config-eula-en.md')).toThrow();
        expect(() => readRepositoryFile('config/config-eula-ru.md')).toThrow();
    });
});
