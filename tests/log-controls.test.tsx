// @vitest-environment jsdom

import React from 'react';
import { invoke } from '@tauri-apps/api/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import i18n from '../src/i18n';
import { LogControls } from '../src/components/LogControls/LogControls';
import { LogText } from '../src/components/LogViewer/LogText';
import { useAppStore } from '../src/store';
import { serializeLogs } from '../src/components/LogViewer/logPresentation';

describe('LogControls clipboard diagnostics', () => {
    beforeEach(async () => {
        vi.mocked(invoke).mockReset();
        await i18n.changeLanguage('en');
        useAppStore.getState().reset();
        useAppStore.setState({
            showGlobalLog: true,
            installLog: [{ timestamp: '15.08.2026 21:00', level: 'info', message: 'Started' }],
        });
    });

    afterEach(() => cleanup());

    it('keeps one adjacent copy button available while the log is closed', () => {
        useAppStore.setState({ showGlobalLog: false });
        render(<LogControls />);
        expect(screen.getByRole('button', { name: 'Copy Log' })).toBeVisible();
        expect(screen.getByRole('button', { name: 'Log' }).parentElement).toBe(
            screen.getByRole('button', { name: 'Copy Log' }).closest('.log-controls')
        );
    });

    it('exposes clipboard failure through the button label', async () => {
        vi.mocked(invoke).mockRejectedValue(new Error('clipboard unavailable'));
        render(<LogControls />);

        fireEvent.click(screen.getByRole('button', { name: 'Copy Log' }));

        expect(await screen.findByRole('button', { name: 'Copy failed' })).toBeVisible();
    });

    it.each([false, true])('copies canonical records when Log is %s', async (open) => {
        vi.mocked(invoke).mockResolvedValue(undefined);
        const logs = [
            ...useAppStore.getState().installLog,
            { timestamp: '', level: 'empty' as const, message: '' },
            {
                timestamp: '15.08.2026 21:01',
                level: 'info' as const,
                message:
                    'Preparation receipt: ' +
                    JSON.stringify({
                        step: 'root',
                        result: 'success',
                        stdoutSha256: 'diagnostic-hash',
                    }),
            },
        ];
        useAppStore.setState({ installLog: logs, showGlobalLog: open });
        render(
            <>
                <LogControls />
                <LogText logs={logs} />
            </>
        );
        const visibleLog = (screen.getByRole('textbox') as HTMLTextAreaElement).value;
        expect(visibleLog).toBe(
            '[15.08.2026 21:00] Started\n\n[15.08.2026 21:01] Preparation receipt: root · success'
        );
        fireEvent.click(screen.getByRole('button', { name: 'Copy Log' }));
        await waitFor(() =>
            expect(invoke).toHaveBeenCalledWith('copy_text', {
                text: serializeLogs(logs),
            })
        );
        expect(screen.getByRole('button', { name: 'Copied' })).toHaveClass('log-controls__copy');
    });

    it('localizes copy feedback with the log closed', async () => {
        await i18n.changeLanguage('ru');
        useAppStore.setState({ showGlobalLog: false });
        vi.mocked(invoke).mockRejectedValue(new Error('clipboard unavailable'));
        render(<LogControls />);
        fireEvent.click(screen.getByRole('button', { name: 'Копировать лог' }));
        expect(await screen.findByRole('button', { name: 'Не удалось скопировать' })).toBeVisible();
    });
});
