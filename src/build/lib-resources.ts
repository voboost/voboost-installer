import fs from 'node:fs';
import crypto from 'node:crypto';
import path from 'node:path';
import { runProcess, type ProcessRunner } from './lib-process.ts';

export interface PrepareResourcesOptions {
    platform: string;
    architecture?: string;
    resourcesDir: string;
    stagedDir: string;
    runCommand?: ProcessRunner;
}

const WINDOWS_ADB_FILES = ['adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll'] as const;
export const ADB_RESOURCE_MANIFEST = 'adb-resources-v1.txt';
const ADB_RESOURCE_MANIFEST_HEADER = 'voboost-adb-resources-v1';

function requireSourceFile(filePath: string): void {
    if (!fs.statSync(filePath, { throwIfNoEntry: false })?.isFile()) {
        throw new Error(`Required ADB resource not found: ${filePath}`);
    }
}

function assertSafeStagingDirectory(stagedDir: string): void {
    if (path.basename(path.resolve(stagedDir)) !== 'resources-staged') {
        throw new Error(`Unsafe staging directory: ${stagedDir}`);
    }
}

function prepareMac(options: PrepareResourcesOptions, _runCommand: ProcessRunner): string[] {
    if (!['arm64', 'aarch64', 'x64', 'x86_64'].includes(options.architecture ?? '')) {
        throw new Error(`Unsupported macOS architecture: ${options.architecture}`);
    }
    return [];
}

function prepareWindows(options: PrepareResourcesOptions): string[] {
    const destinationDirectory = path.join(options.stagedDir, 'win');
    fs.mkdirSync(destinationDirectory, { recursive: true });
    return WINDOWS_ADB_FILES.map((fileName) => {
        const sourcePath = path.join(options.resourcesDir, 'win', fileName);
        requireSourceFile(sourcePath);
        const destinationPath = path.join(destinationDirectory, fileName);
        fs.copyFileSync(sourcePath, destinationPath);
        return destinationPath;
    });
}

function writeResourceManifest(
    platform: string,
    stagedDir: string,
    stagedFiles: readonly string[]
): void {
    const entries = stagedFiles
        .map((filePath) => {
            const relativePath = path.relative(stagedDir, filePath).split(path.sep).join('/');
            if (
                relativePath.length === 0 ||
                relativePath.startsWith('../') ||
                path.isAbsolute(relativePath)
            ) {
                throw new Error(`ADB resource escaped the staging directory: ${filePath}`);
            }
            const bytes = fs.readFileSync(filePath);
            return {
                relativePath,
                size: bytes.byteLength,
                sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
            };
        })
        .sort((left, right) => left.relativePath.localeCompare(right.relativePath, 'en'));

    const lines = [
        ADB_RESOURCE_MANIFEST_HEADER,
        `platform\t${platform}`,
        ...entries.map((entry) => `${entry.relativePath}\t${entry.size}\t${entry.sha256}`),
    ];
    fs.writeFileSync(path.join(stagedDir, ADB_RESOURCE_MANIFEST), `${lines.join('\n')}\n`, {
        encoding: 'utf8',
        mode: 0o644,
    });
}

export function prepareResources(options: PrepareResourcesOptions): string[] {
    assertSafeStagingDirectory(options.stagedDir);
    fs.rmSync(options.stagedDir, { recursive: true, force: true });
    fs.mkdirSync(options.stagedDir, { recursive: true });

    let stagedFiles: string[];
    switch (options.platform) {
        case 'darwin':
            stagedFiles = prepareMac(options, options.runCommand ?? runProcess);
            break;
        case 'win32':
            stagedFiles = prepareWindows(options);
            break;
        case 'linux':
            stagedFiles = [];
            break;
        default:
            throw new Error(`Unsupported build platform: ${options.platform}`);
    }
    writeResourceManifest(options.platform, options.stagedDir, stagedFiles);
    return stagedFiles;
}
