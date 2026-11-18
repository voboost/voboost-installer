import { invoke } from '@tauri-apps/api/core';

export function readLicenseDocument(name: string): Promise<string> {
    return invoke('read_license_document', { name });
}
