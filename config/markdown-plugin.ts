import type { Plugin } from 'vite';

interface MarkdownProcessor {
    processSync(source: string): { toString(): string };
}

let markdownPromise: Promise<MarkdownProcessor> | undefined;

function importNodeModule<T>(specifier: string): Promise<T> {
    // Keep build-only parser dependencies outside Vite's module graph. Vite
    // otherwise transforms the entire unified ecosystem before it can process
    // the first application module.
    return import(/* @vite-ignore */ specifier) as Promise<T>;
}

async function getMarkdownProcessor(): Promise<MarkdownProcessor> {
    if (!markdownPromise) {
        markdownPromise = Promise.all([
            importNodeModule<typeof import('unified')>('unified'),
            importNodeModule<typeof import('remark-parse')>('remark-parse'),
            importNodeModule<typeof import('remark-gfm')>('remark-gfm'),
            importNodeModule<typeof import('remark-rehype')>('remark-rehype'),
            importNodeModule<typeof import('rehype-stringify')>('rehype-stringify'),
        ]).then(
            ([
                { unified },
                { default: remarkParse },
                { default: remarkGfm },
                { default: remarkRehype },
                { default: rehypeStringify },
            ]) =>
                unified()
                    .use(remarkParse)
                    .use(remarkGfm)
                    .use(remarkRehype, {
                        // Installer Markdown is version-controlled build input.
                        // Existing content intentionally uses trusted HTML such as
                        // <br>.
                        allowDangerousHtml: true,
                    })
                    .use(rehypeStringify, { allowDangerousHtml: true })
        );
    }

    return markdownPromise;
}

export async function compileMarkdownModule(source: string): Promise<string> {
    const markdown = await getMarkdownProcessor();
    const html = String(markdown.processSync(source));

    return [
        `const html = ${JSON.stringify(html)};`,
        'const attributes = {};',
        'export { html, attributes };',
    ].join('\n');
}

export function installerMarkdownPlugin(): Plugin {
    return {
        name: 'voboost-installer-markdown',
        enforce: 'pre',
        async transform(source, id) {
            const path = id.split('?', 1)[0];
            if (!path.endsWith('.md')) {
                return null;
            }

            return {
                code: await compileMarkdownModule(source),
                map: null,
            };
        },
    };
}
