import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import zlib from 'node:zlib';

/** Deduplicate whole macOS notice bodies without changing original bytes.
 *
 * No network or extraction: registry
 * .crate archives must already be cached. Run with --supplements pointing to
 * the original texts directory recorded by macMissingOriginalNotices in
 * src/build/license-provenance.json. Default mode verifies; --write
 * regenerates the notice and its compaction metadata. The reviewed inventory
 * is deliberately retained in full; this tool does not decide which license
 * alternative to use. */

const ROOT = path.resolve(import.meta.dirname, '../..');
const NOTICE = path.join(ROOT, 'src-tauri/resources/licenses/installer-mac-rust-NOTICES.txt');
const PROVENANCE = path.join(ROOT, 'src/build/license-provenance.json');
const HEADER = Buffer.from(
    'macOS installer Rust dependency notices\n' +
        'Conservative reviewed inventory: registry components and exact-revision supplements.\n' +
        'All declared license alternatives and original notice bodies are retained.\n' +
        'Only byte-identical whole files share a TEXT entry; no text is normalized.\n' +
        "Each component's source-file mapping identifies its full original text below.\n" +
        "Voboost's license does not replace these upstream terms.\n\n"
);
const TEXTS = Buffer.from('=== FULL TEXTS ===\n\n');
const TEXT_HEADER = /=== TEXT (T[0-9]+) sha256=([a-f0-9]{64}) bytes=([0-9]+) ===\n/;

export function sha256(data: Buffer): string {
    return crypto.createHash('sha256').update(data).digest('hex');
}

export function compactJson(value: unknown): string {
    return JSON.stringify(value);
}

export interface SourceFile {
    file: string;
    source: string;
    body: Buffer;
}
export type Component = {
    name: string;
    version: string;
    license: string;
    source: string;
    revision?: string;
    files: SourceFile[];
};
export function identityOf(component: Component): Record<string, string> {
    const result: Record<string, string> = {
        name: component.name,
        version: component.version,
        license: component.license,
        source: component.source,
    };
    if (component.revision) result.revision = component.revision;
    return result;
}

export function ordered(components: Component[]): Component[] {
    const result = [...components].sort((a, b) =>
        [a.name, a.version, a.revision ?? ''].join('\u0000') <
        [b.name, b.version, b.revision ?? ''].join('\u0000')
            ? -1
            : 1
    );
    const identities = result.map((component) => compactJson(identityOf(component)));
    if (new Set(identities).size !== identities.length)
        throw new Error('Duplicate component identity');
    for (const component of result) {
        const keys = component.files.map((source) => `${source.file}\u0000${source.source}`);
        if (new Set(keys).size !== keys.length) throw new Error('Duplicate source-file mapping');
        for (const source of component.files) {
            if (source.body.length === 0) throw new Error('Empty original text');
            new TextDecoder('utf-8', { fatal: true }).decode(source.body);
        }
    }
    return result;
}

export function render(components: Component[]): Buffer {
    const bodies = new Map<Buffer, string>();
    const sections: Buffer[] = [HEADER];
    for (const component of ordered(components)) {
        sections.push(Buffer.from(`=== COMPONENT ${compactJson(identityOf(component))} ===\n`));
        for (const source of component.files) {
            const known = [...bodies.entries()].find(([body]) => body.equals(source.body));
            if (!known) {
                const textId = `T${String(bodies.size + 1).padStart(3, '0')}`;
                bodies.set(source.body, textId);
                sections.push(
                    Buffer.from(
                        `${compactJson({
                            file: source.file,
                            source: source.source,
                            text: textId,
                        })}\n`
                    )
                );
            } else {
                sections.push(
                    Buffer.from(
                        `${compactJson({
                            file: source.file,
                            source: source.source,
                            text: known[1],
                        })}\n`
                    )
                );
            }
        }
        sections.push(Buffer.from('=== END COMPONENT ===\n\n'));
    }
    sections.push(TEXTS);
    for (const [body, textId] of bodies) {
        sections.push(
            Buffer.from(`=== TEXT ${textId} sha256=${sha256(body)} bytes=${body.length} ===\n`)
        );
        sections.push(body);
        sections.push(Buffer.from(`\n=== END TEXT ${textId} ===\n\n`));
    }
    return Buffer.concat(sections);
}

/** Parse mappings and length-delimited bodies independently of the renderer. */
export function verify(
    data: Buffer,
    components: Component[]
): {
    components: number;
    sourceFiles: number;
    uniqueTexts: number;
} {
    if (!data.subarray(0, HEADER.length).equals(HEADER)) throw new Error('Changed notice header');
    let offset = HEADER.length;
    const mappings: [string, Buffer][] = [];
    const prefix = '=== COMPONENT ';
    const suffix = ' ===';
    for (const component of ordered(components)) {
        const end = data.indexOf('\n', offset);
        if (end < 0) throw new Error('Missing component mapping');
        const line = data.subarray(offset, end).toString('utf-8');
        if (!line.startsWith(prefix) || !line.endsWith(suffix))
            throw new Error('Missing component mapping');
        const parsed = JSON.parse(line.slice(prefix.length, -suffix.length));
        if (JSON.stringify(parsed) !== compactJson(identityOf(component)))
            throw new Error('Changed component identity');
        offset = end + 1;
        for (const expected of component.files) {
            const mappingEnd = data.indexOf('\n', offset);
            if (mappingEnd < 0) throw new Error('Missing source-file mapping');
            let mapping: { file: string; source: string; text: string };
            try {
                mapping = JSON.parse(data.subarray(offset, mappingEnd).toString('utf-8'));
            } catch {
                throw new Error('Invalid source-file mapping');
            }
            if (
                mapping === null ||
                Object.keys(mapping).length !== 3 ||
                mapping.file !== expected.file ||
                mapping.source !== expected.source
            )
                throw new Error('Changed source-file mapping');
            mappings.push([mapping.text, expected.body]);
            offset = mappingEnd + 1;
        }
        const ending = '=== END COMPONENT ===\n\n';
        if (data.subarray(offset, offset + ending.length).toString() !== ending)
            throw new Error('Missing or extra source-file mapping');
        offset += ending.length;
    }
    if (data.subarray(offset, offset + TEXTS.length).toString() !== TEXTS.toString())
        throw new Error('Missing full-text section or extra component');
    offset += TEXTS.length;
    const texts = new Map<string, Buffer>();
    const hashes = new Set<string>();
    while (offset < data.length) {
        const anchored = TEXT_HEADER.exec(data.subarray(offset).toString('latin1'));
        if (!anchored || anchored.index !== 0) throw new Error('Invalid full-text header');
        const textId = anchored[1];
        const digest = anchored[2];
        const length = Number(anchored[3]);
        const start = offset + anchored[0].length;
        const body = data.subarray(start, start + length);
        const ending = `\n=== END TEXT ${textId} ===\n\n`;
        if (
            body.length !== length ||
            sha256(body) !== digest ||
            data.subarray(start + length, start + length + ending.length).toString() !== ending
        )
            throw new Error('Changed or incomplete full text');
        if (texts.has(textId) || hashes.has(digest))
            throw new Error('Duplicate text ID or full-text body');
        texts.set(textId, body);
        hashes.add(digest);
        offset = start + length + ending.length;
    }
    for (const [textId, expected] of mappings) {
        if (!texts.get(textId)?.equals(expected))
            throw new Error('Source body missing or mapped to a different text');
    }
    const expectedIds = new Set(mappings.map(([textId]) => textId));
    if (texts.size !== expectedIds.size || [...texts.keys()].some((id) => !expectedIds.has(id)))
        throw new Error('Unmapped full text');
    return {
        components: components.length,
        sourceFiles: mappings.length,
        uniqueTexts: texts.size,
    };
}

/** Minimal ustar reader for cached .crate archives (regular files only). */
interface ArchiveEntry {
    name: string;
    data: Buffer;
}
export function readTarGz(archive: Buffer): ArchiveEntry[] {
    const tar = zlib.gunzipSync(archive);
    const entries: ArchiveEntry[] = [];
    let offset = 0;
    while (offset + 512 <= tar.length) {
        const header = tar.subarray(offset, offset + 512);
        if (header.every((byte) => byte === 0)) break;
        const name = header.subarray(0, 100).toString('utf-8').replace(/\0+$/, '');
        const sizeField = header
            .subarray(124, 136)
            .toString('utf-8')
            .replace(/[\0 ]+$/, '');
        const size = parseInt(sizeField, 8);
        const type = header[156];
        if (type === 0x30 || type === 0) {
            const start = offset + 512;
            entries.push({ name, data: tar.subarray(start, start + size) });
        }
        offset += 512 + Math.ceil(size / 512) * 512;
    }
    return entries;
}

interface PackageLock {
    name: string;
    version: string;
    checksum?: string;
}

function parseCargoLock(text: string): PackageLock[] {
    const packages: PackageLock[] = [];
    const pattern = /\[\[package\]\]\s*([\s\S]*?)(?=\n\[\[package\]\]|\n\[|$)/g;
    let match: RegExpExecArray | null;
    while ((match = pattern.exec(text))) {
        const block = match[1];
        const name = /name = "((?:[^"\\]|\\.)*)"/.exec(block)?.[1];
        const version = /version = "((?:[^"\\]|\\.)*)"/.exec(block)?.[1];
        const checksum = /checksum = "([0-9a-f]{64})"/.exec(block)?.[1];
        if (name && version) packages.push({ name, version, checksum });
    }
    return packages;
}

export function loadSources(
    provenance: {
        sourceLocks: Record<string, string>;
        macRust: {
            packages: Array<{ name: string; version: string; license: string; files: string[] }>;
        };
        macMissingOriginalNotices: {
            packages: Array<{
                name: string;
                version: string;
                license: string;
                repository: string;
                revision: string;
                originalNotices?: Array<{ path: string; sha256: string; sourceUrl?: string }>;
                additionalLicenseTexts?: Array<{
                    path: string;
                    sha256: string;
                    sourceUrl?: string;
                }>;
                canonicalReferencedTerms?: Array<{
                    plainText: { path: string; sha256: string };
                    sourceUrl: string;
                }>;
            }>;
        };
    },
    registryCache: string,
    supplements: string
): Component[] {
    const lockBytes = fs.readFileSync(path.join(ROOT, 'src-tauri/Cargo.lock'));
    if (sha256(lockBytes) !== provenance.sourceLocks['src-tauri/Cargo.lock'])
        throw new Error('Cargo.lock differs from the reviewed source inventory');
    const lock = new Map(
        parseCargoLock(lockBytes.toString('utf-8')).map((entry) => [
            `${entry.name}\u0000${entry.version}`,
            entry,
        ])
    );
    const components: Component[] = [];
    for (const packageDescription of provenance.macRust.packages) {
        const { name, version } = packageDescription;
        const locked = lock.get(`${name}\u0000${version}`);
        const archives = fs
            .readdirSync(registryCache, { withFileTypes: true, recursive: true } as never)
            .map((entry) =>
                path.join(
                    (entry as unknown as { parentPath: string }).parentPath,
                    (entry as unknown as { name: string }).name
                )
            )
            .filter((candidate) => path.basename(candidate) === `${name}-${version}.crate`)
            .sort();
        if (!archives.length)
            throw new Error(`Missing cached registry archive: ${name} ${version}`);
        const archiveBytes = fs.readFileSync(archives[0]);
        if (!locked || sha256(archiveBytes) !== locked.checksum)
            throw new Error(`Registry archive differs from Cargo.lock: ${name} ${version}`);
        const url = `https://crates.io/crates/${name}/${version}`;
        const root = `${name}-${version}/`;
        const entries = readTarGz(archiveBytes).filter(
            (entry) =>
                entry.name.startsWith(root) &&
                !entry.name.slice(root.length).includes('/') &&
                /^(LICENSE|COPYING|NOTICE|COPYRIGHT)/i.test(entry.name.slice(root.length))
        );
        const noticeNames = entries.map((entry) => entry.name.slice(root.length)).sort();
        if (noticeNames.join('\u0000') !== [...packageDescription.files].sort().join('\u0000'))
            throw new Error(`Registry notice inventory changed: ${name} ${version}`);
        const files: SourceFile[] = [...packageDescription.files].sort().map((file) => {
            const entry = entries.find((candidate) => candidate.name === root + file);
            if (!entry) throw new Error(`Missing registry original: ${name} ${file}`);
            return { file, source: url, body: entry.data };
        });
        components.push({ name, version, license: packageDescription.license, source: url, files });
    }
    const missing = new Set(
        provenance.macRust.packages
            .filter((entry) => entry.files.length === 0)
            .map((entry) => `${entry.name}\u0000${entry.version}`)
    );
    const upstream = provenance.macMissingOriginalNotices.packages;
    if (
        new Set(upstream.map((entry) => `${entry.name}\u0000${entry.version}`)).size !==
            missing.size ||
        !upstream.every((entry) => missing.has(`${entry.name}\u0000${entry.version}`))
    )
        throw new Error('Exact-revision supplements do not cover the registry gaps');
    for (const packageDescription of upstream) {
        const rows = [
            ...(packageDescription.originalNotices ?? []),
            ...(packageDescription.additionalLicenseTexts ?? []),
            ...(packageDescription.canonicalReferencedTerms ?? []).map((row) => ({
                path: row.plainText.path,
                sha256: row.plainText.sha256,
                sourceUrl: row.sourceUrl,
            })),
        ];
        const files: SourceFile[] = rows.map((row) => {
            const file = path.resolve(supplements, row.path);
            if (!file.startsWith(path.resolve(supplements) + path.sep))
                throw new Error('Supplement path leaves its source directory');
            const body = fs.readFileSync(file);
            if (sha256(body) !== row.sha256)
                throw new Error(`Supplement differs from reviewed original: ${row.path}`);
            return { file: row.path, source: row.sourceUrl ?? row.path, body };
        });
        if (!files.length) throw new Error('Empty exact-revision supplement');
        components.push({
            name: packageDescription.name,
            version: packageDescription.version,
            license: packageDescription.license,
            source: packageDescription.repository,
            revision: packageDescription.revision,
            files,
        });
    }
    return ordered(components);
}

/** Change only the macRust compaction property, preserving other source bytes. */
export function withCompaction(source: string, metadata: unknown): string {
    const match = /^    "macRust": /m.exec(source);
    if (!match) throw new Error('Missing macRust provenance');
    const start = match.index + match[0].length;
    const length = jsonSpan(source, start);
    let section = source.slice(start, start + length);
    const encoded = JSON.stringify(metadata, null, 4).replace(/\n/g, '\n        ');
    const current = /^        "compaction": /m.exec(section);
    if (current) {
        const valueStart = current.index + current[0].length;
        const valueLength = jsonSpan(section, valueStart);
        section = section.slice(0, valueStart) + encoded + section.slice(valueStart + valueLength);
    } else {
        const ending = '\n    }';
        if (!section.endsWith(ending)) throw new Error('Unexpected macRust provenance layout');
        section = section.slice(0, -ending.length) + `,\n        "compaction": ${encoded}` + ending;
    }
    return source.slice(0, start) + section + source.slice(start + length);
}

/** Length of the JSON value starting exactly at `start` in `source`. */
function jsonSpan(source: string, start: number): number {
    let depth = 0;
    let inString = false;
    let escaped = false;
    for (let index = start; index < source.length; index++) {
        const character = source[index];
        if (escaped) {
            escaped = false;
            continue;
        }
        if (character === '\\' && inString) {
            escaped = true;
            continue;
        }
        if (character === '"') inString = !inString;
        if (inString) continue;
        if (character === '{' || character === '[') depth++;
        if (character === '}' || character === ']') {
            depth--;
            if (depth === 0) return index - start + 1;
        }
    }
    throw new Error('Unbounded JSON value');
}

export function metrics(data: Buffer): {
    bytes: number;
    gzip9Bytes: number;
    sha256: string;
} {
    return {
        bytes: data.length,
        gzip9Bytes: zlib.gzipSync(data, { level: 9, mtime: 0 } as zlib.ZlibOptions).length,
        sha256: sha256(data),
    };
}

function parseArguments(argv: string[]) {
    const options: { registryCache: string; supplements: string; write: boolean } = {
        registryCache: path.join(process.env.HOME ?? '', '.cargo/registry/cache'),
        supplements: '',
        write: false,
    };
    for (let index = 0; index < argv.length; index++) {
        const argument = argv[index];
        if (argument === '--write') options.write = true;
        else if (argument === '--registry-cache') options.registryCache = argv[++index];
        else if (argument === '--supplements') options.supplements = argv[++index];
        else throw new Error(`Unknown argument: ${argument}`);
    }
    if (!options.supplements) throw new Error('--supplements is required');
    return options;
}

export function main(argv: string[]): string {
    const options = parseArguments(argv);
    const provenance = JSON.parse(fs.readFileSync(PROVENANCE, 'utf-8'));
    const components = loadSources(provenance, options.registryCache, options.supplements);
    const before = fs.readFileSync(NOTICE);
    const after = render(components);
    const counts = verify(after, components);
    const inventory = components.map((component) => ({
        ...identityOf(component),
        files: component.files.map((source) => ({
            file: source.file,
            source: source.source,
            sha256: sha256(source.body),
        })),
    }));
    const metadata = {
        schemaVersion: 1,
        generator: 'src/build/mac-rust-notices.ts',
        scope: 'Entire reviewed inventory retained; no target or license-alternative filtering',
        deduplication: 'Byte-exact complete original files; no whitespace or newline normalization',
        ...counts,
        sourceInventorySha256: sha256(Buffer.from(compactJson(inventory))),
        noticeSha256: sha256(after),
    };
    if (options.write) {
        fs.writeFileSync(NOTICE, after);
        fs.writeFileSync(
            PROVENANCE,
            withCompaction(fs.readFileSync(PROVENANCE, 'utf-8'), metadata)
        );
    } else {
        verify(before, components);
        const existing = provenance.macRust.compaction;
        if (
            !before.equals(after) ||
            existing === undefined ||
            JSON.stringify(existing) !== JSON.stringify(metadata)
        )
            throw new Error('Notice or compaction provenance needs regeneration');
    }
    return JSON.stringify(
        {
            verified: counts,
            before: metrics(before),
            after: metrics(after),
            sourceInventorySha256: metadata.sourceInventorySha256,
        },
        null,
        2
    );
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(import.meta.filename)) {
    process.stdout.write(main(process.argv.slice(2)) + '\n');
}
