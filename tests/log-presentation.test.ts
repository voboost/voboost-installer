import { describe, expect, it } from 'vitest';
import { formatLogs, summarizeLogMessage } from '../src/components/LogViewer/logPresentation';

describe('structured diagnostic log presentation', () => {
    const message =
        'Install preparation receipt: ' +
        JSON.stringify({
            step: 'root',
            context: 'preflight',
            result: 'failed',
            attempt: 2,
            exitCode: 1,
            error: 'permission denied',
            stdoutSha256: 'full-hash',
        });
    it('shows step, result, retry and failure without hash inventory', () => {
        expect(summarizeLogMessage(message)).toBe(
            'Install preparation receipt: preflight · root · failed · attempt 2 · exit 1 · permission denied'
        );
    });
    it('retains the complete receipt for full diagnostics and copying', () => {
        const logs = [{ timestamp: 'now', level: 'error' as const, message }];
        expect(formatLogs(logs, true)).toBe(`[now] ${message}`);
        expect(formatLogs(logs)).not.toContain('full-hash');
        expect(logs[0].message).toBe(message);
    });
    it('preserves malformed or unrelated JSON and ordinary messages', () => {
        for (const text of ['failed {broken', 'Receipt: {"other":true}', 'Connected'])
            expect(summarizeLogMessage(text)).toBe(text);
    });
});
