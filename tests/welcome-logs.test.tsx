// @vitest-environment jsdom

import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import i18n from '../src/i18n';
import { WelcomeScreen } from '../src/screens/WelcomeScreen';
import { useAppStore } from '../src/store';

const logs = vi.hoisted(() => ({ downloadLogs: vi.fn() }));

vi.mock('react-use-wizard', () => ({ useWizard: () => ({ nextStep: vi.fn() }) }));
vi.mock('../src/services/logs', () => logs);
vi.mock('../src/hooks/useDarkMode', () => ({ useDarkMode: () => false }));

describe('WelcomeScreen log download', () => {
    beforeEach(async () => {
        vi.clearAllMocks();
        await i18n.changeLanguage('en');
        useAppStore.getState().reset();
        useAppStore.setState({
            language: 'en',
            connectedDevice: {
                serial: 'vehicle-1',
                state: 'device',
                model: 'Voyah',
                product: 'voyah',
            },
        });
    });

    afterEach(cleanup);

    it('does not offer vehicle log download before a new installation', () => {
        render(<WelcomeScreen />);
        expect(screen.queryByRole('button', { name: 'Download logs' })).not.toBeInTheDocument();
        expect(logs.downloadLogs).not.toHaveBeenCalled();
    });
});
