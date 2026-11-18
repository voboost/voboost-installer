// CI-only explicit compiler input acquisition. Local preparation never downloads.
import { createHash } from 'node:crypto';
import { lstatSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, relative, join, resolve } from 'node:path';
import { inflateRawSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';

const expected: Record<string, string> = {
    'platforms/android-34/android.jar':
        '6cea1df3efb77103ac3e2beb9bf4718964b0e0869ab16d39d29d5cbae1c147ad',
    'platforms/android-34/data/api-versions.xml':
        '593f46c4040b82d3da01fc535826cbbfeea3ebfb91b956c0b01e4d478d6b7e9e',
    'build-tools/34.0.0/lib/d8.jar':
        'd43c8a94c9b1f1da1a7cc49c32b81e8cee1708b37ee8b530a81a0688222b42c0',
};
const archives = [
    {
        url: 'https://dl.google.com/android/repository/platform-34-ext7_r03.zip',
        sha1: '1f2e9478d6a7601425ceaa553311dc43191f103d',
        files: {
            '/android.jar': 'platforms/android-34/android.jar',
            '/data/api-versions.xml': 'platforms/android-34/data/api-versions.xml',
        },
    },
    // D8 is platform-independent Java. Select the same archived JAR bytes on
    // every host; no native macOS tool from this archive is extracted or run.
    {
        url: 'https://dl.google.com/android/repository/build-tools_r34-macosx.zip',
        sha1: '00e1301387028f33753e38274401694e1a27c62f',
        files: {
            '/lib/d8.jar': 'build-tools/34.0.0/lib/d8.jar',
        },
    },
];
export function extractCompilerInput(zip: Buffer, suffix: string): Buffer {
    let end = zip.length - 22;
    while (end >= Math.max(0, zip.length - 65557) && zip.readUInt32LE(end) !== 0x06054b50) end--;
    if (end < 0 || zip.readUInt32LE(end) !== 0x06054b50) throw new Error('invalid SDK ZIP footer');
    const count = zip.readUInt16LE(end + 10);
    let offset = zip.readUInt32LE(end + 16);
    const found: Buffer[] = [];
    for (let i = 0; i < count; i++) {
        if (zip.readUInt32LE(offset) !== 0x02014b50) throw new Error('invalid SDK ZIP directory');
        const method = zip.readUInt16LE(offset + 10),
            compressed = zip.readUInt32LE(offset + 20),
            size = zip.readUInt32LE(offset + 24);
        const length = zip.readUInt16LE(offset + 28),
            extra = zip.readUInt16LE(offset + 30),
            comment = zip.readUInt16LE(offset + 32);
        const name = zip.subarray(offset + 46, offset + 46 + length).toString('utf8');
        if (name.endsWith(suffix)) {
            const kind = (zip.readUInt32LE(offset + 38) >>> 16) & 0xf000;
            if (
                size > 128 * 1024 * 1024 ||
                !/^[A-Za-z0-9._-]+$/.test(name.slice(0, -suffix.length)) ||
                ['.', '..'].includes(name.slice(0, -suffix.length)) ||
                (kind !== 0 && kind !== 0x8000)
            )
                throw new Error('unsafe SDK ZIP entry');
            const local = zip.readUInt32LE(offset + 42);
            if (zip.readUInt32LE(local) !== 0x04034b50)
                throw new Error('invalid SDK ZIP local entry');
            const start = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
            const bytes = zip.subarray(start, start + compressed);
            const decoded =
                method === 0
                    ? bytes
                    : method === 8
                      ? inflateRawSync(bytes, { maxOutputLength: 128 * 1024 * 1024 })
                      : null;
            if (!decoded || decoded.length !== size)
                throw new Error('SDK ZIP entry size or method differs');
            found.push(decoded);
        }
        offset += 46 + length + extra + comment;
    }
    if (found.length !== 1)
        throw new Error(`SDK ZIP has ambiguous or missing compiler input ${suffix}`);
    return found[0];
}
export async function acquireObservationSdk(destination: string): Promise<void> {
    const output = resolve(destination);
    const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
    const within = relative(root, output);
    if (
        isAbsolute(within) ||
        within.startsWith('..') ||
        !within.replaceAll('\\', '/').startsWith('build/')
    )
        throw new Error('SDK acquisition output must be below the installer build directory');
    let parent = root;
    for (const part of within.split(/[\\/]/)) {
        parent = join(parent, part);
        try {
            if (lstatSync(parent).isSymbolicLink())
                throw new Error('symlink SDK acquisition output');
        } catch (error) {
            if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
        }
    }
    if (existsSync(output)) throw new Error('observation SDK input output already exists');
    mkdirSync(output, { recursive: true, mode: 0o700 });
    const provenance = [];
    for (const archive of archives) {
        const response = await fetch(archive.url, { signal: AbortSignal.timeout(120_000) });
        if (!response.ok || !response.body) throw new Error('SDK input acquisition failed');
        const chunks: Buffer[] = [];
        let length = 0;
        for await (const chunk of response.body) {
            length += chunk.length;
            if (length > 256 * 1024 * 1024) throw new Error('oversized SDK input archive');
            chunks.push(Buffer.from(chunk));
        }
        const zip = Buffer.concat(chunks);
        if (createHash('sha1').update(zip).digest('hex') !== archive.sha1)
            throw new Error('SDK archive identity differs');
        for (const [suffix, relative] of Object.entries(archive.files)) {
            const path = join(output, relative);
            mkdirSync(join(path, '..'), { recursive: true, mode: 0o700 });
            const bytes = extractCompilerInput(zip, suffix);
            if (createHash('sha256').update(bytes).digest('hex') !== expected[relative])
                throw new Error('SDK compiler file SHA256 differs');
            writeFileSync(path, bytes, { flag: 'wx', mode: 0o600 });
        }
        provenance.push({
            url: archive.url,
            sha1: archive.sha1,
            sha256: createHash('sha256').update(zip).digest('hex'),
        });
    }
    writeFileSync(join(output, 'sdk-archive-provenance.json'), JSON.stringify(provenance) + '\n', {
        flag: 'wx',
        mode: 0o600,
    });
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    await acquireObservationSdk(process.argv[2] ?? 'build/observation-sdk');
}
