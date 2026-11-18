import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { resolveProjectPaths } from './lib-project.ts';
import { prepareResources, type PrepareResourcesOptions } from './lib-resources.ts';

export type PrepareBuildResourcesOptions = Partial<PrepareResourcesOptions>;

export function prepareBuildResources(options: PrepareBuildResourcesOptions = {}): string[] {
    const paths = resolveProjectPaths();
    const environmentStaged = process.env.VOBOOST_STAGED_RESOURCES_DIRECTORY;
    if (environmentStaged && !path.isAbsolute(environmentStaged)) {
        throw new Error('VOBOOST_STAGED_RESOURCES_DIRECTORY must be absolute');
    }
    return prepareResources({
        platform: options.platform ?? process.platform,
        architecture:
            options.architecture ?? process.env.VOBOOST_TARGET_ARCHITECTURE ?? process.arch,
        resourcesDir: options.resourcesDir ?? paths.resourcesDirectory,
        stagedDir: options.stagedDir ?? environmentStaged ?? paths.stagedResourcesDirectory,
        runCommand: options.runCommand,
    });
}

function isMainModule(): boolean {
    return (
        process.argv[1] !== undefined &&
        fileURLToPath(import.meta.url) === path.resolve(process.argv[1])
    );
}

if (isMainModule()) {
    prepareBuildResources();
}
