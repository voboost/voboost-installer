import { invoke } from '@tauri-apps/api/core';
export type CompatibilityFact<T> = { value: T } | { unknown: string };
export interface DeviceCompatibility {
    schemaVersion: 1;
    deviceSerial: string;
    status: 'supported' | 'unsupported' | 'unknown';
    facts: {
        chip: CompatibilityFact<'8155' | 'nxp'>;
        vehicle: CompatibilityFact<'free' | 'dreamer'>;
        android: CompatibilityFact<9 | 11>;
        market: CompatibilityFact<'china' | 'global'>;
    };
}
export async function inspectDeviceCompatibility(
    deviceSerial: string
): Promise<DeviceCompatibility> {
    const result = await invoke<DeviceCompatibility>('inspect_device_compatibility', {
        deviceSerial,
    });
    if (
        result?.schemaVersion !== 1 ||
        result.deviceSerial !== deviceSerial ||
        !['supported', 'unsupported', 'unknown'].includes(result.status)
    )
        throw new Error('Invalid OEM compatibility response');
    const { chip, vehicle, android, market } = result.facts ?? {};
    if (
        result.status === 'supported' &&
        (!chip ||
            !('value' in chip) ||
            !['8155', 'nxp'].includes(chip.value) ||
            !vehicle ||
            !('value' in vehicle) ||
            !['free', 'dreamer'].includes(vehicle.value) ||
            !android ||
            !('value' in android) ||
            ![9, 11].includes(android.value) ||
            !market ||
            !('value' in market) ||
            !['china', 'global'].includes(market.value))
    )
        throw new Error('Incomplete OEM compatibility facts');
    return result;
}
