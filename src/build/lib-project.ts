import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const BUILD_DIRECTORY = path.dirname(fileURLToPath(import.meta.url));

export const PROJECT_DIRECTORY = path.resolve(BUILD_DIRECTORY, '../..');

export interface ProjectPaths {
    projectDirectory: string;
    resourcesDirectory: string;
    stagedResourcesDirectory: string;
    tauriDirectory: string;
    tauriTargetDirectory: string;
}

export interface ProjectMetadata {
    name: string;
    version: string;
    productName: string;
    mainBinaryName: string;
}

function readJson(filePath: string): unknown {
    return JSON.parse(fs.readFileSync(filePath, 'utf8')) as unknown;
}

function requireObject(value: unknown, description: string): Record<string, unknown> {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        throw new Error(`${description} must be a JSON object`);
    }
    return value as Record<string, unknown>;
}

function requireString(value: unknown, description: string): string {
    if (typeof value !== 'string' || value.trim() === '') {
        throw new Error(`${description} must be a non-empty string`);
    }
    return value;
}

export function resolveProjectPaths(projectDirectory = PROJECT_DIRECTORY): ProjectPaths {
    const tauriDirectory = path.join(projectDirectory, 'src-tauri');
    return {
        projectDirectory,
        resourcesDirectory: path.join(tauriDirectory, 'resources/adb'),
        stagedResourcesDirectory: path.join(tauriDirectory, 'resources-staged'),
        tauriDirectory,
        tauriTargetDirectory: path.join(tauriDirectory, 'target'),
    };
}

export function loadProjectMetadata(projectDirectory = PROJECT_DIRECTORY): ProjectMetadata {
    const packageJson = requireObject(
        readJson(path.join(projectDirectory, 'package.json')),
        'package.json'
    );
    const tauriConfig = requireObject(
        readJson(path.join(projectDirectory, 'src-tauri/tauri.conf.json')),
        'tauri.conf.json'
    );
    return {
        name: requireString(packageJson.name, 'package.json name'),
        version: requireString(packageJson.version, 'package.json version'),
        productName: requireString(tauriConfig.productName, 'Tauri productName'),
        mainBinaryName: requireString(tauriConfig.mainBinaryName, 'Tauri mainBinaryName'),
    };
}
