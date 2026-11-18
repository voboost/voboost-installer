import { readdirSync, readFileSync } from 'node:fs';
import { extname, join, relative } from 'node:path';

import { describe, expect, it } from 'vitest';

const OPEN_SPEC_ROOT = join(process.cwd(), 'openspec');
const TEXT_EXTENSIONS = new Set(['.json', '.md', '.yaml', '.yml']);
const CYRILLIC = /[\u0400-\u04ff]/u;
// Published archive entries are immutable. These two legacy files predate the
// English-only rule and contain exact Russian source quotations; new archive
// entries are not grandfathered.
const LEGACY_ARCHIVE_LANGUAGE_EXCEPTIONS = new Set([
    'openspec/changes/archive/2026-07-03-docs-unified-cli-surface/tasks.md',
    'openspec/changes/archive/2026-07-03-rename-rearm-to-restore/proposal.md',
]);

function textArtifacts(directory: string): string[] {
    return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) {
            return textArtifacts(path);
        }
        return entry.isFile() && TEXT_EXTENSIONS.has(extname(entry.name)) ? [path] : [];
    });
}

describe('OpenSpec language governance', () => {
    it('keeps every OpenSpec text artifact English-only', () => {
        const violations = textArtifacts(OPEN_SPEC_ROOT).flatMap((path) => {
            const repositoryPath = relative(process.cwd(), path);
            if (LEGACY_ARCHIVE_LANGUAGE_EXCEPTIONS.has(repositoryPath)) {
                return [];
            }
            return readFileSync(path, 'utf8')
                .split('\n')
                .flatMap((line, index) =>
                    CYRILLIC.test(line) ? [`${repositoryPath}:${index + 1}: ${line}`] : []
                );
        });

        expect(violations).toEqual([]);
    });
});
