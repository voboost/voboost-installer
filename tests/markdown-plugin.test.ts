import fs from 'node:fs';
import { describe, expect, it } from 'vitest';
import { compileMarkdownModule, installerMarkdownPlugin } from '../config/markdown-plugin.js';

interface PackageManifest {
    devDependencies: Record<string, string>;
}

describe('installer Markdown build adapter', () => {
    it('exports rendered HTML and empty attributes while preserving trusted inline HTML', async () => {
        const compiled = await compileMarkdownModule(
            '# Title\n\nUse **Voboost**.<br>\n\n[License](https://example.test/license).\n\n' +
                '| Track | Ready |\n| --- | --- |\n| production | yes |\n'
        );
        const moduleUrl = `data:text/javascript,${encodeURIComponent(compiled)}`;
        const rendered = (await import(moduleUrl)) as {
            html: string;
            attributes: Record<string, unknown>;
        };

        expect(rendered.html).toBe(
            '<h1>Title</h1>\n<p>Use <strong>Voboost</strong>.<br></p>\n' +
                '<p><a href="https://example.test/license">License</a>.</p>\n' +
                '<table>\n<thead>\n<tr>\n<th>Track</th>\n<th>Ready</th>\n</tr>\n</thead>\n' +
                '<tbody>\n<tr>\n<td>production</td>\n<td>yes</td>\n</tr>\n</tbody>\n</table>'
        );
        expect(rendered.attributes).toEqual({});
    });

    it('uses the maintained parser directly instead of the abandoned adapter', () => {
        const manifest = JSON.parse(fs.readFileSync('package.json', 'utf8')) as PackageManifest;

        expect(manifest.devDependencies).toHaveProperty('unified');
        expect(manifest.devDependencies).toHaveProperty('remark-parse');
        expect(manifest.devDependencies).toHaveProperty('remark-gfm');
        expect(manifest.devDependencies).toHaveProperty('remark-rehype');
        expect(manifest.devDependencies).toHaveProperty('rehype-stringify');
        expect(manifest.devDependencies).not.toHaveProperty('markdown-it');
        expect(manifest.devDependencies).not.toHaveProperty('vite-plugin-markdown');
    });

    it('transforms Markdown module IDs, including Vite query suffixes, and ignores other files', async () => {
        const plugin = installerMarkdownPlugin();
        expect(plugin.name).toBe('voboost-installer-markdown');
        expect(typeof plugin.transform).toBe('function');

        const transform = plugin.transform as (
            source: string,
            id: string
        ) => Promise<{ code: string; map: null } | null>;
        const markdownModule = await transform('# Query', '/content/query.md?import');

        expect(markdownModule?.code).toContain('<h1>Query</h1>');
        expect(markdownModule?.map).toBeNull();
        await expect(transform('export {};', '/src/plain.ts')).resolves.toBeNull();
    });
});
