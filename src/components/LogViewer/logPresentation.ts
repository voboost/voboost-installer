import type { LogEntry } from '../../store/types';

export function summarizeLogMessage(message: string): string {
    const start = message.indexOf('{');
    if (start < 0) return message;
    try {
        const receipt: unknown = JSON.parse(message.slice(start));
        if (!receipt || typeof receipt !== 'object' || Array.isArray(receipt)) return message;
        const data = receipt as Record<string, unknown>;
        if (typeof data.step !== 'string' || typeof data.result !== 'string') return message;
        const details = [
            data.context,
            data.step,
            data.result,
            typeof data.attempt === 'number' ? `attempt ${data.attempt}` : null,
            typeof data.exitCode === 'number' && data.exitCode !== 0
                ? `exit ${data.exitCode}`
                : null,
            typeof data.error === 'string' ? data.error : null,
        ].filter((value) => typeof value === 'string' && value.length > 0);
        return `${message.slice(0, start).trim()} ${details.join(' · ')}`;
    } catch {
        return message;
    }
}

export function formatLogs(logs: LogEntry[], full = false, levels = false): string {
    return logs
        .filter((entry) => entry.level !== 'debug')
        .map((entry) =>
            entry.level === 'empty'
                ? ''
                : `[${entry.timestamp}] ${levels ? `[${entry.level.toUpperCase()}] ` : ''}${full ? entry.message : summarizeLogMessage(entry.message)}`
        )
        .join('\n');
}

export function serializeLogs(logs: LogEntry[]): string {
    return logs
        .filter((entry) => entry.level !== 'empty')
        .map((entry, index) =>
            JSON.stringify({
                schemaVersion: 1,
                sequence: entry.sequence ?? index + 1,
                timestamp: entry.timestamp,
                source: entry.source ?? { kind: 'installer', id: 'gui' },
                level:
                    entry.level === 'error' || entry.level === 'warn'
                        ? 'error'
                        : entry.level === 'debug'
                          ? 'debug'
                          : 'info',
                component: entry.component ?? 'installer',
                message: entry.message,
                fields: entry.fields ?? (entry.level === 'success' ? { outcome: 'success' } : {}),
            })
        )
        .join('\n');
}
