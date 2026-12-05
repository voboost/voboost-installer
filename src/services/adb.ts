import { invoke } from '@tauri-apps/api/core';
import type { AdbDevice } from '../types/adb';
import type { UninstallOutcome } from '../types/management';

export async function startAdbServer(): Promise<void> {
    return invoke('start_adb_server');
}

export async function getDevices(): Promise<AdbDevice[]> {
    return invoke('get_devices');
}

export async function runDeviceInstall(deviceSerial: string, force = false): Promise<void> {
    return invoke('run_device_install', {
        deviceSerial,
        force,
    });
}

export async function runDeviceUpdate(deviceSerial: string): Promise<void> {
    return invoke('run_device_update', { deviceSerial });
}

export async function runUninstall(deviceSerial: string): Promise<UninstallOutcome> {
    return invoke('run_device_uninstall', { deviceSerial });
}

export async function runRestore(deviceSerial: string): Promise<void> {
    return invoke('run_device_restore', { deviceSerial });
}
