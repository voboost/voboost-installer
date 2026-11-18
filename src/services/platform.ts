import { invoke } from '@tauri-apps/api/core';

export type PlatformType = 'macos' | 'windows' | 'linux';
export type PlatformGeneration = 'old' | 'new';

export interface PlatformOverride {
    family: PlatformType;
    generation: PlatformGeneration;
}

export interface PlatformInfo {
    platform: PlatformType;
    hasUsbC: boolean;
}

export function getOs(): PlatformType {
    const ua = window.navigator.userAgent.toLowerCase();
    if (ua.includes('mac')) {
        return 'macos';
    } else if (ua.includes('win')) {
        return 'windows';
    } else if (ua.includes('linux')) {
        return 'linux';
    }
    throw new Error('Unsupported host operating system');
}

export async function hasUsbTypeC(): Promise<boolean> {
    return invoke('has_usb_type_c');
}

export async function requestAppExit(): Promise<void> {
    return invoke('request_app_exit');
}

export function parsePlatformOverride(value: unknown): PlatformOverride | null {
    if (value === null) return null;
    if (
        typeof value !== 'object' ||
        Array.isArray(value) ||
        Object.keys(value).sort().join(',') !== 'family,generation'
    ) {
        throw new Error('Platform override response is not a closed object');
    }
    const { family, generation } = value as Record<string, unknown>;
    if (
        (family !== 'windows' && family !== 'macos' && family !== 'linux') ||
        (generation !== 'old' && generation !== 'new')
    ) {
        throw new Error('Platform override response contains an unsupported variant');
    }
    return { family, generation };
}

export function platformInfoFromOverride(override: PlatformOverride): PlatformInfo {
    return {
        platform: override.family,
        hasUsbC: override.generation === 'new',
    };
}

export async function getPlatformOverride(): Promise<PlatformOverride | null> {
    return parsePlatformOverride(await invoke<unknown>('get_platform_override'));
}
