import { invoke } from '@tauri-apps/api/core';

export interface DiagnosticResult {
    path: string;
    completeness: 'complete' | 'partial' | 'failed';
    issues: string[];
    installerLogPath: string | null;
}

export async function downloadLogs(deviceSerial: string): Promise<DiagnosticResult | null> {
    return invoke<DiagnosticResult | null>('download_logs', { deviceSerial });
}
