import { deflateRawSync, constants as zlibConstants } from 'node:zlib';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import {
    closeSync,
    constants,
    fstatSync,
    openSync,
    lstatSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    rmSync,
    writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const digest = (bytes: Uint8Array): string => createHash('sha256').update(bytes).digest('hex');
const inputs = {
    'platforms/android-34/data/api-versions.xml':
        '593f46c4040b82d3da01fc535826cbbfeea3ebfb91b956c0b01e4d478d6b7e9e',
    'platforms/android-34/android.jar':
        '6cea1df3efb77103ac3e2beb9bf4718964b0e0869ab16d39d29d5cbae1c147ad',
    'build-tools/34.0.0/lib/d8.jar':
        'd43c8a94c9b1f1da1a7cc49c32b81e8cee1708b37ee8b530a81a0688222b42c0',
};
export function regular(path: string): Buffer {
    if (lstatSync(path).isSymbolicLink())
        throw new Error(`unsafe observation build input: ${path}`);
    const descriptor = openSync(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
    try {
        const stat = fstatSync(descriptor);
        if (!stat.isFile() || stat.size > 128 * 1024 * 1024)
            throw new Error(`unsafe observation build input: ${path}`);
        return readFileSync(descriptor);
    } finally {
        closeSync(descriptor);
    }
}
export function dexDefinitions(dex: Buffer): string[] {
    if (dex.subarray(0, 8).toString('ascii') !== 'dex\n039\0')
        throw new Error('unexpected DEX version');
    const stringOffset = dex.readUInt32LE(60),
        typeOffset = dex.readUInt32LE(68);
    const count = dex.readUInt32LE(96),
        offset = dex.readUInt32LE(100);
    return Array.from({ length: count }, (_, i) => {
        const type = dex.readUInt32LE(offset + 32 * i);
        const stringIndex = dex.readUInt32LE(typeOffset + 4 * type);
        let start = dex.readUInt32LE(stringOffset + 4 * stringIndex);
        while ((dex[start++] & 0x80) !== 0) {
            /* Skip ULEB128 character count. */
        }
        const end = dex.indexOf(0, start);
        if (end < start) throw new Error('invalid DEX class descriptor');
        return dex.subarray(start, end).toString('utf8');
    });
}
export function auditApi28(api: string, references: string): void {
    const unescape = (value: string): string =>
        value.replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&amp;', '&');
    const reads: Record<string, string[]> = {
        'android/accessibilityservice/AccessibilityServiceInfo': ['getCapabilities'],
        'android/app/UiAutomation': [
            'getServiceInfo',
            'setServiceInfo',
            'getWindows',
            'getRootInActiveWindow',
            'waitForIdle',
            'injectInputEvent',
        ],
        'android/view/accessibility/AccessibilityWindowInfo': [
            'getId',
            'getType',
            'getLayer',
            'isActive',
            'isFocused',
            'isAccessibilityFocused',
            'getTitle',
            'getBoundsInScreen',
            'getRoot',
            'recycle',
        ],
        'android/view/accessibility/AccessibilityNodeInfo': [
            'obtain',
            'getPackageName',
            'getWindowId',
            'refresh',
            'getText',
            'getViewIdResourceName',
            'getClassName',
            'getContentDescription',
            'isCheckable',
            'isChecked',
            'isClickable',
            'isEnabled',
            'isFocusable',
            'isFocused',
            'isScrollable',
            'isLongClickable',
            'isPassword',
            'isSelected',
            'isVisibleToUser',
            'getBoundsInScreen',
            'getChildCount',
            'getChild',
            'recycle',
        ],
        'android/os/Process': ['myUid'],
        'android/os/SystemClock': ['uptimeMillis', 'sleep'],
        'android/util/Base64': ['decode'],
        'android/view/MotionEvent': ['obtain', 'setSource', 'recycle'],
        'android/system/Os': ['lstat', 'open', 'fstat'],
        'android/system/OsConstants': ['S_ISDIR', 'S_ISREG'],
        'android/graphics/Rect': ['<init>'],
    };
    if (
        /java\/lang\/reflect|java\/lang\/Runtime[.]exec|java\/lang\/ProcessBuilder|java\/lang\/System[.]load/.test(
            references
        )
    )
        throw new Error('forbidden helper execution or reflection reference');
    const declarations = new Map<string, { since: number; body: string }>();
    for (const match of api.matchAll(
        /<class name="([^"]+)" since="(\d+)"[^>]*>([\s\S]*?)<\/class>/g
    )) {
        declarations.set(match[1], { since: Number(match[2]), body: match[3] });
    }
    let verified = 0;
    for (const match of references.matchAll(
        /(?:Methodref|InterfaceMethodref|Fieldref)\s+[^\n]*?\/\/ (android\/[^.]+)\.([^:]+):([^\n ]+)/g
    )) {
        verified++;
        const owner = match[1],
            name = match[2].replaceAll('"', ''),
            descriptor = match[3];
        // API30-only read: runtime dispatch gates this exact descriptor on SDK 30.
        if (
            owner === 'android/app/UiAutomation' &&
            name === 'getWindowsOnAllDisplays' &&
            descriptor === '()Landroid/util/SparseArray;'
        )
            continue;
        if (
            owner === 'android/util/SparseArray' &&
            name === 'get' &&
            descriptor === '(I)Ljava/lang/Object;'
        )
            continue;
        // Fixed AOSP 28 local accessibility cache boundary; no lookup or mutation API.
        // AccessibilityInteractionClient.java getInstance/clearCache, android-9.0.0_r1.
        if (
            owner === 'android/view/accessibility/AccessibilityInteractionClient' &&
            ((name === 'getInstance' &&
                descriptor === '()Landroid/view/accessibility/AccessibilityInteractionClient;') ||
                (name === 'clearCache' && descriptor === '()V'))
        )
            continue;
        // Exact hidden Android9 framework APIs used only by the closed diagnostic mode.
        // Source: AOSP android-9.0.0_r61 core/jni/android_os_Debug.cpp1146–1165.
        // No reflection or generic hidden API exemption is permitted.
        if (
            owner === 'android/os/Debug' &&
            descriptor === '(ILjava/lang/String;I)Z' &&
            ['dumpJavaBacktraceToFileTimeout', 'dumpNativeBacktraceToFileTimeout'].includes(name)
        )
            continue;
        // Exact read-only Android9 package Binder APIs. Compile-only declarations never enter DEX.
        // AOSP android-9.0.0_r61 ActivityThread.java1782 and IPackageManager.aidl78.
        if (
            (owner === 'android/app/ActivityThread' &&
                name === 'getPackageManager' &&
                descriptor === '()Landroid/content/pm/IPackageManager;') ||
            (owner === 'android/content/pm/IPackageManager' &&
                name === 'getInstalledPackages' &&
                descriptor === '(II)Landroid/content/pm/ParceledListSlice;') ||
            (owner === 'android/content/pm/ParceledListSlice' &&
                name === 'getList' &&
                descriptor === '()Ljava/util/List;') ||
            (owner === 'android/content/pm/IPackageManager' &&
                name === 'getApplicationInfo' &&
                descriptor === '(Ljava/lang/String;II)Landroid/content/pm/ApplicationInfo;')
        )
            continue;
        const declaration = declarations.get(owner);
        if (!declaration || declaration.since > 28)
            throw new Error(`post-28 Android class: ${owner}`);
        const target = descriptor.startsWith('(') ? name + descriptor : name;
        let found = false;
        for (const member of declaration.body.matchAll(
            /<(method|field) name="([^"]+)"([^>]*)\/>/g
        )) {
            if (unescape(member[2]) !== target) continue;
            const since = / since="(\d+)"/.exec(member[3]);
            if (since && Number(since[1]) > 28)
                throw new Error(`post-28 Android API: ${owner}.${target}`);
            found = true;
        }
        // Public API21 Os.kill(int, int) is used by the closed ANR SIGQUIT fallback.
        // Keep this approval descriptor-specific and require normal API28 verification below.
        const approvedAnrSignal =
            owner === 'android/system/Os' && name === 'kill' && descriptor === '(II)V';
        if (descriptor.startsWith('(') && !reads[owner]?.includes(name) && !approvedAnrSignal)
            throw new Error(`unapproved observation API: ${owner}.${name}`);
        if (!found) throw new Error(`unverified API28 member: ${owner}.${target}`);
    }
    if (verified < 30) throw new Error('Android API audit found too few references');
}
function writeGenerated(path: string, bytes: string | Buffer): void {
    const descriptor = openSync(
        path,
        constants.O_WRONLY | constants.O_CREAT | constants.O_TRUNC | (constants.O_NOFOLLOW ?? 0),
        0o600
    );
    try {
        writeFileSync(descriptor, bytes);
    } finally {
        closeSync(descriptor);
    }
}
function classes(directory: string): string[] {
    return readdirSync(directory, { withFileTypes: true })
        .flatMap((entry) => {
            const path = join(directory, entry.name);
            if (entry.isSymbolicLink()) throw new Error('symlink in compiler output');
            return entry.isDirectory() ? classes(path) : [path];
        })
        .sort();
}
function crc32(bytes: Buffer): number {
    let crc = 0xffffffff;
    for (const byte of bytes) {
        crc ^= byte;
        for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
    return (crc ^ 0xffffffff) >>> 0;
}
// One deterministic DEFLATE entry, fixed DOS epoch and no host-specific ZIP attributes.
function jar(dex: Buffer): Buffer {
    const name = Buffer.from('classes.dex');
    // Dynamic Huffman keeps the embedded command within the Windows argv bound.
    // Pinned Node/zlib provenance and two clean builds retain byte reproducibility.
    const compressed = deflateRawSync(dex, {
        level: 9,
        strategy: zlibConstants.Z_DEFAULT_STRATEGY,
    });
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(8, 8);
    local.writeUInt16LE(33, 12);
    local.writeUInt32LE(crc32(dex), 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(dex.length, 22);
    local.writeUInt16LE(name.length, 26);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(8, 10);
    central.writeUInt16LE(33, 14);
    central.writeUInt32LE(crc32(dex), 16);
    central.writeUInt32LE(compressed.length, 20);
    central.writeUInt32LE(dex.length, 24);
    central.writeUInt16LE(name.length, 28);
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50);
    end.writeUInt16LE(1, 8);
    end.writeUInt16LE(1, 10);
    end.writeUInt32LE(central.length + name.length, 12);
    end.writeUInt32LE(local.length + name.length + compressed.length, 16);
    return Buffer.concat([local, name, compressed, central, name, end]);
}
export function prepareObservation(output: string, sdk: string, jdk: string): void {
    if (process.versions.node !== '24.13.0')
        throw new Error('observation preparation requires Node24.13.0');
    if (!sdk || !jdk)
        throw new Error('ANDROID_SDK_ROOT and JAVA_HOME are explicit observation compiler inputs');
    const hashes = Object.fromEntries(
        Object.entries(inputs).map(([relative, expected]) => {
            const actual = digest(regular(join(sdk, relative)));
            if (actual !== expected)
                throw new Error(`observation toolchain hash mismatch: ${relative}`);
            return [relative, actual];
        })
    );
    const source = 'observation/src/ru/voboost/installer/observation/Main.java';
    const serializer = 'observation/src/ru/voboost/installer/observation/Xml.java';
    const metadata = 'observation/src/ru/voboost/installer/observation/WindowMetadata.java';
    const inventory = 'observation/src/ru/voboost/installer/observation/PackageInventory.java';
    const cacheStub =
        'observation/stubs/android/view/accessibility/AccessibilityInteractionClient.java';
    const debugStub = 'observation/stubs/android/os/Debug.java';
    const stub = 'observation/stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java';
    const activityStub = 'observation/stubs/android/app/ActivityThread.java';
    const packageStub = 'observation/stubs/android/content/pm/IPackageManager.java';
    const sliceStub = 'observation/stubs/android/content/pm/ParceledListSlice.java';
    const sourceHashes = Object.fromEntries(
        [
            source,
            serializer,
            metadata,
            inventory,
            stub,
            debugStub,
            cacheStub,
            activityStub,
            packageStub,
            sliceStub,
            'src/build/observation-helper.ts',
        ].map((path) => [path, digest(regular(join(root, path)))])
    );
    const executable = (tool: string): string =>
        join(jdk, 'bin', tool + (process.platform === 'win32' ? '.exe' : ''));
    const run = (tool: string, args: string[]): string =>
        execFileSync(executable(tool), args, {
            encoding: 'utf8',
            timeout: 60000,
            stdio: ['ignore', 'pipe', 'pipe'],
        }).trim();
    const javac = run('javac', ['-version']);
    if (!/^javac 17[.]/.test(javac)) throw new Error('observation compiler requires JDK17');
    const temp = mkdtempSync(join(tmpdir(), 'voboost-observation-'));
    try {
        const builds: Buffer[] = [];
        for (let i = 0; i < 2; i++) {
            const stage = join(temp, String(i));
            const declarations = join(stage, 'stub');
            const compiled = join(stage, 'classes');
            const dex = join(stage, 'dex');
            for (const directory of [declarations, compiled, dex])
                mkdirSync(directory, { recursive: true, mode: 0o700 });
            const android = join(sdk, 'platforms/android-34/android.jar');
            const common = ['--release', '8', '-g:none', '-encoding', 'UTF-8'];
            run('javac', [
                ...common,
                '-classpath',
                android,
                '-d',
                declarations,
                join(root, stub),
                join(root, debugStub),
                join(root, cacheStub),
                join(root, activityStub),
                join(root, packageStub),
                join(root, sliceStub),
            ]);
            run('javac', [
                ...common,
                '-classpath',
                [declarations, android].join(process.platform === 'win32' ? ';' : ':'),
                '-d',
                compiled,
                join(root, source),
                join(root, serializer),
                join(root, metadata),
                join(root, inventory),
            ]);
            const definitions = classes(compiled);
            if (
                definitions.some(
                    (path) =>
                        !path.replaceAll('\\', '/').includes('ru/voboost/installer/observation/')
                )
            )
                throw new Error('unexpected helper class definition');
            auditApi28(
                regular(join(sdk, 'platforms/android-34/data/api-versions.xml')).toString('utf8'),
                run('javap', ['-verbose', ...definitions])
            );
            run('java', [
                '-cp',
                join(sdk, 'build-tools/34.0.0/lib/d8.jar'),
                'com.android.tools.r8.D8',
                '--release',
                '--min-api',
                '28',
                '--lib',
                android,
                '--output',
                dex,
                ...definitions,
            ]);
            const dexBytes = regular(join(dex, 'classes.dex'));
            const dexClasses = dexDefinitions(dexBytes);
            if (
                dexClasses.length !== 13 ||
                dexClasses.some(
                    (name) =>
                        !/^Lru\/voboost\/installer\/observation\/(?:Main(?:\$(?:Window|Capture|Preflight|Gesture|1|2|3|4|5))?|Xml|WindowMetadata|PackageInventory);$/.test(
                            name
                        )
                )
            )
                throw new Error('unexpected DEX definition or embedded declaration stub');
            builds.push(jar(dexBytes));
        }
        if (!builds[0].equals(builds[1])) throw new Error('observation clean builds differ');
        mkdirSync(output, { recursive: true, mode: 0o700 });
        if (lstatSync(output).isSymbolicLink() || !lstatSync(output).isDirectory())
            throw new Error('unsafe observation output directory');
        for (const name of ['helper.jar', 'provenance.json', 'helper-manifest.txt']) {
            try {
                if (lstatSync(join(output, name)).isSymbolicLink())
                    throw new Error('symlink observation output');
            } catch (error) {
                if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
            }
        }
        writeGenerated(join(output, 'helper.jar'), builds[0]);

        writeGenerated(
            join(output, 'provenance.json'),
            JSON.stringify({
                schema: 1,
                javac,
                javacSha256: digest(regular(executable('javac'))),
                javaSha256: digest(regular(executable('java'))),
                javapSha256: digest(regular(executable('javap'))),
                jdkModulesSha256: digest(regular(join(jdk, 'lib/modules'))),
                javaVersion: run('java', ['--version']),
                d8Version: run('java', [
                    '-cp',
                    join(sdk, 'build-tools/34.0.0/lib/d8.jar'),
                    'com.android.tools.r8.D8',
                    '--version',
                ]),
                node: process.versions.node,
                zlib: process.versions.zlib,
                documentedArchiveOrigins: [
                    'https://dl.google.com/android/repository/platform-34-ext7_r03.zip',
                    'https://dl.google.com/android/repository/build-tools_r34-macosx.zip',
                ],
                inputs: hashes,
                sources: sourceHashes,
                size: builds[0].length,
                sha256: digest(builds[0]),
                minApi: 28,
                compileApi: 34,
                entrypoint: 'ru.voboost.installer.observation.Main',
                reproducibleCleanBuilds: 2,
            }) + '\n'
        );
        const provenance = regular(join(output, 'provenance.json'));
        writeGenerated(
            join(output, 'helper-manifest.txt'),
            [
                'voboost-observation-helper-v1',
                `helper.jar\t${builds[0].length}\t${digest(builds[0])}`,
                `provenance.json\t${provenance.length}\t${digest(provenance)}`,
                ...Object.entries(sourceHashes).map(([path, hash]) => `${path}\t${hash}`),
            ].join('\n') + '\n'
        );
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    prepareObservation(
        resolve(process.argv[2] ?? join(root, 'build/observation')),
        process.env.ANDROID_SDK_ROOT ?? '',
        process.env.JAVA_HOME ?? ''
    );
}
