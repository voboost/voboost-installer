// @vitest-environment jsdom

import React from 'react';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import i18n from '../src/i18n';
import { LogText } from '../src/components/LogViewer';

const logs = [{ timestamp: '15.08.2026 21:00', level: 'info' as const, message: 'Started' }];

describe('compact LogText', () => {
    beforeEach(async () => {
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('keeps receipt details compact without a full diagnostics switch', () => {
        const message =
            'Preparation receipt: ' +
            JSON.stringify({ step: 'root', result: 'success', stdoutSha256: 'diagnostic-hash' });
        render(<LogText logs={[...logs, { ...logs[0], message }]} />);
        expect(screen.getByRole('textbox', { name: 'Log' })).toHaveValue(
            '[15.08.2026 21:00] Started\n[15.08.2026 21:00] Preparation receipt: root · success'
        );
        expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
        expect(screen.getByRole('textbox')).toHaveAttribute('readonly');
    });

    it('updates the real textarea and localizes its accessible name', async () => {
        await i18n.changeLanguage('ru');
        const view = render(<LogText logs={logs} />);
        expect(screen.getByRole('textbox', { name: 'Лог' })).toHaveValue(
            '[15.08.2026 21:00] Started'
        );
        view.rerender(<LogText logs={[...logs, { ...logs[0], message: 'Finished' }]} />);
        expect(screen.getByRole('textbox', { name: 'Лог' })).toHaveValue(
            '[15.08.2026 21:00] Started\n[15.08.2026 21:00] Finished'
        );
    });
});
