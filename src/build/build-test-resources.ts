import { prepareBuildResources } from './build-resources.ts';

// Cargo host tests validate resource inventory, permissions, size and digest.
// Packaging uses build-resources.ts and additionally strips and signs macOS ADB.
prepareBuildResources({ runCommand: () => undefined });
