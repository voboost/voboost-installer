// @vitest-environment jsdom

import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CompleteScreen } from '../src/screens/CompleteScreen';
import { InstallScreen } from '../src/screens/InstallScreen';
import i18n from '../src/i18n';
import { useAppStore } from '../src/store';

const installApi = vi.hoisted(() => ({
    initializeInstall: vi.fn().mockResolvedValue(true),
    startInstall: vi.fn(),
    isInstalling: false,
}));

vi.mock('react-use-wizard', () => ({
    useWizard: () => ({ nextStep: vi.fn(), previousStep: vi.fn() }),
}));
vi.mock('../src/hooks/useInstall', () => ({ useInstall: () => installApi }));
vi.mock('../src/services/platform', () => ({ requestAppExit: vi.fn() }));

describe('uninstall-specific GUI copy', () => {
    beforeEach(async () => {
        await i18n.changeLanguage('en');
        vi.clearAllMocks();
        useAppStore.getState().reset();
        useAppStore.setState({
            language: 'en',
            isUninstalling: true,
            installStatus: 'success',
            installSteps: [],
        });
    });

    afterEach(cleanup);

    it('labels the pending action as uninstall', async () => {
        useAppStore.setState({ installStatus: 'idle' });
        render(<InstallScreen />);

        expect(await screen.findByRole('button', { name: 'Start Uninstall' })).toBeVisible();
        expect(screen.queryByRole('button', { name: 'Start Installation' })).toBeNull();
    });

    it('shows uninstall progress and success without installation copy', async () => {
        render(<InstallScreen />);

        expect(await screen.findByRole('heading', { name: 'Removing Voboost' })).toBeVisible();
        expect(screen.getByText(i18n.t('uninstall.success'))).toBeVisible();
        expect(screen.queryByText(/Installation completed successfully/i)).toBeNull();
    });

    it('reports verified terminal absence without install or extra-reboot claims', () => {
        render(<CompleteScreen />);

        expect(screen.getByRole('heading', { name: 'Voboost removed' })).toBeVisible();
        expect(
            screen.getByText(/app and the changes it made have been removed from the vehicle/i)
        ).toBeVisible();
        expect(screen.queryByText(/successfully installed/i)).toBeNull();
        expect(screen.queryByText(/reboot.*recommended/i)).toBeNull();
    });

    it('keeps Russian uninstall copy aligned', async () => {
        await i18n.changeLanguage('ru');
        useAppStore.setState({ language: 'ru' });

        render(<CompleteScreen />);
        expect(screen.getByRole('heading', { name: 'Voboost удалён' })).toBeVisible();
        expect(
            screen.getByText(/Приложение и внесённые им изменения удалены из автомобиля/i)
        ).toBeVisible();
        expect(screen.queryByText(/успешно установлен/i)).toBeNull();
    });
});
