import { beforeEach, expect, it } from 'vitest';
import { useAppStore } from '../src/store';
import { serializeLogs } from '../src/components/LogViewer/logPresentation';

beforeEach(() => useAppStore.getState().reset());

it('preserves the originating backend clock and stream identity through copy', () => {
    const record = {
        schemaVersion: 1 as const,
        sequence: 57,
        timestamp: '2026-10-26T07:01:02.003Z',
        source: { kind: 'installer', id: 'desktop' },
        level: 'info' as const,
        component: 'usb',
        message: 'Connected\nnext line',
        fields: { serial: 'test-device' },
    };
    useAppStore.getState().addLogEntry(record);
    const output = serializeLogs(useAppStore.getState().installLog);
    expect(output.split('\n')).toHaveLength(1);
    expect(JSON.parse(output)).toEqual(record);
});

it('debug retention cannot evict actual errors or milestones', () => {
    const add = useAppStore.getState().addLogEntry;
    add({ level: 'error', message: 'actual failure' });
    add({ level: 'info', message: 'stage complete' });
    for (let i = 0; i < 2005; i++) add({ level: 'debug', message: `probe ${i}` });
    const logs = useAppStore.getState().installLog;
    expect(logs.filter((e) => e.level === 'debug')).toHaveLength(2000);
    expect(logs.some((e) => e.message === 'actual failure')).toBe(true);
    expect(logs.some((e) => e.message === 'stage complete')).toBe(true);
    const records = serializeLogs(logs)
        .split('\n')
        .map((line) => JSON.parse(line));
    expect(records.every((r) => ['debug', 'info', 'error'].includes(r.level))).toBe(true);
});

it('success is an info outcome rather than a fourth log level', () => {
    useAppStore.getState().addLogEntry({ level: 'success', message: 'done' });
    const entry = useAppStore.getState().installLog[0];
    expect(entry.level).toBe('info');
    expect(entry.fields).toEqual({ outcome: 'success' });
    expect(entry.timestamp).toMatch(/^\d{4}-\d\d-\d\dT.*\.\d{3}Z$/);
});
