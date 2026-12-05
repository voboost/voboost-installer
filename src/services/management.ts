import { invoke } from '@tauri-apps/api/core';
import type {
    DeviceOperation,
    StartupInspection,
    StartupMode,
    UninstallOutcome,
} from '../types/management';

export async function inspectInstallerStartup(deviceSerial: string): Promise<StartupInspection> {
    return invoke('inspect_installer_startup', { deviceSerial });
}

export async function setStartupMode(deviceSerial: string, mode: StartupMode): Promise<void> {
    return invoke('set_startup_mode', { deviceSerial, mode });
}

export async function retryCurrentOperation(
    deviceSerial: string,
    operation: DeviceOperation,
    expectedTransactionId: string,
    expectedStatusSequence: number
): Promise<UninstallOutcome | null> {
    return invoke('retry_current_operation', {
        deviceSerial,
        operation,
        expectedTransactionId,
        expectedStatusSequence,
    });
}
