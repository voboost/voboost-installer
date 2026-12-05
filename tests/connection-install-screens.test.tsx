// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FluentProvider, webLightTheme } from '@fluentui/react-components';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../src/i18n';
import { ConnectionScreen } from '../src/screens/ConnectionScreen';
import { InstallScreen } from '../src/screens/InstallScreen';
import { WelcomeScreen } from '../src/screens/WelcomeScreen';
import { useAppStore } from '../src/store';

const oem = vi.hoisted(() => ({ inspect: vi.fn() }));
vi.mock('../src/services/compatibility', () => ({ inspectDeviceCompatibility: oem.inspect }));
const supportedFacts = {
    chip: { value: '8155' },
    vehicle: { value: 'free' },
    android: { value: 9 },
    market: { value: 'china' },
};
const navigation = vi.hoisted(() => ({ nextStep: vi.fn(), previousStep: vi.fn() }));
const connection = vi.hoisted(() => ({
    platform: { platform: 'macos', hasUsbC: true, error: null } as {
        platform: 'macos' | 'windows' | 'linux' | null;
        hasUsbC: boolean | null;
        error: string | null;
    },
    adb: {
        connectedDevice: undefined,
        unauthorizedDevice: undefined,
        error: null,
        startPolling: vi.fn(),
        stopPolling: vi.fn(),
    } as {
        connectedDevice:
            | { serial: string; state: string; model: string; product: string; usb: string }
            | undefined;
        unauthorizedDevice:
            | { serial: string; state: string; model: string; product: string; usb: string }
            | undefined;
        error: string | null;
        startPolling: ReturnType<typeof vi.fn>;
        stopPolling: ReturnType<typeof vi.fn>;
    },
}));
const install = vi.hoisted(() => ({
    initializeInstall: vi.fn(),
    startInstall: vi.fn(),
    isInstalling: false,
}));

vi.mock('react-use-wizard', () => ({ useWizard: () => navigation }));
vi.mock('../src/hooks', () => ({
    useAdbDevices: () => connection.adb,
    usePlatform: () => connection.platform,
}));
vi.mock('../src/hooks/useInstall', () => ({ useInstall: () => install }));

function provider(content: React.ReactNode) {
    return <FluentProvider theme={webLightTheme}>{content}</FluentProvider>;
}

const voyah = {
    serial: 'vehicle-1',
    state: 'device',
    model: 'Voyah Free',
    product: 'free',
    usb: '1-1',
};

describe('ConnectionScreen device admission', () => {
    beforeEach(async () => {
        vi.resetAllMocks();
        oem.inspect.mockImplementation(async (deviceSerial: string) => ({
            schemaVersion: 1,
            deviceSerial,
            status: 'supported',
            facts: supportedFacts,
        }));
        useAppStore.getState().reset();
        connection.platform = { platform: 'macos', hasUsbC: true, error: null };
        connection.adb = {
            connectedDevice: undefined,
            unauthorizedDevice: undefined,
            error: null,
            startPolling: vi.fn(),
            stopPolling: vi.fn(),
        };
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('admits one recognized Voyah device and advances only on an explicit click', async () => {
        connection.adb.connectedDevice = voyah;
        const view = render(provider(<ConnectionScreen />));

        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('connected'));
        expect(useAppStore.getState().connectedDevice).toEqual(voyah);
        expect(screen.getByText(/Connected.*Voyah Free/u)).toBeVisible();
        expect(connection.adb.startPolling).toHaveBeenCalledOnce();

        fireEvent.click(screen.getByRole('button', { name: 'Next' }));
        await waitFor(() => expect(navigation.nextStep).toHaveBeenCalledOnce());
        expect(useAppStore.getState().installLog).toEqual(
            expect.arrayContaining([
                expect.objectContaining({ message: 'Connected to vehicle: Voyah Free' }),
                expect.objectContaining({ message: 'Proceeding to installation' }),
            ])
        );

        view.unmount();
        expect(connection.adb.stopPolling).toHaveBeenCalledOnce();
    });

    it('rejects an authorized non-Voyah device without retaining it as the target', async () => {
        connection.adb.connectedDevice = {
            serial: 'phone-1',
            state: 'device',
            model: 'Pixel',
            product: 'panther',
            usb: '1-2',
        };
        oem.inspect.mockResolvedValue({
            schemaVersion: 1,
            deviceSerial: 'phone-1',
            status: 'unsupported',
            facts: { ...supportedFacts, vehicle: { unknown: 'unrecognized-value' } },
        });
        render(provider(<ConnectionScreen />));

        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('error'));
        expect(useAppStore.getState().connectedDevice).toBeNull();
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
        expect(useAppStore.getState().installLog).toContainEqual(
            expect.objectContaining({
                level: 'error',
                message: 'OEM compatibility not confirmed: unsupported',
            })
        );
    });

    it('does not log duplicate events or a false connection when polling recreates an unrecognized device', async () => {
        const device = { ...voyah, model: 'Android SDK', product: 'sdk' };
        oem.inspect.mockImplementation(async (deviceSerial: string) => ({
            schemaVersion: 1,
            deviceSerial,
            status: 'unsupported',
            facts: { ...supportedFacts, vehicle: { unknown: 'unrecognized-value' } },
        }));
        connection.adb.connectedDevice = device;
        const view = render(provider(<ConnectionScreen />));
        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('error'));
        act(() => useAppStore.getState().clearLog());
        for (let poll = 0; poll < 3; poll += 1) {
            connection.adb.connectedDevice = { ...device };
            view.rerender(provider(<ConnectionScreen />));
        }
        expect(useAppStore.getState().installLog).toHaveLength(0);
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
        connection.adb.connectedDevice = undefined;
        view.rerender(provider(<ConnectionScreen />));
        connection.adb.connectedDevice = { ...device };
        view.rerender(provider(<ConnectionScreen />));
        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('error'));
        expect(
            useAppStore
                .getState()
                .installLog.filter(
                    (entry) => entry.message === 'OEM compatibility not confirmed: unsupported'
                )
        ).toHaveLength(1);
    });

    it('admits supported OEM facts with generic A9 display metadata and repeats inspection before Next', async () => {
        connection.adb.connectedDevice = {
            ...voyah,
            model: 'Android_SDK_built_for_arm64',
            product: 'sdk_gphone64_arm64',
        };
        render(provider(<ConnectionScreen />));
        await waitFor(() => expect(screen.getByRole('button', { name: 'Next' })).toBeEnabled());
        expect(oem.inspect).toHaveBeenCalledOnce();
        expect(install.startInstall).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole('button', { name: 'Next' }));
        await waitFor(() => expect(navigation.nextStep).toHaveBeenCalledOnce());
        expect(oem.inspect).toHaveBeenCalledTimes(2);
    });

    it('does not trust cached supported facts when the fresh Next inspection fails', async () => {
        connection.adb.connectedDevice = voyah;
        render(provider(<ConnectionScreen />));
        await waitFor(() => expect(screen.getByRole('button', { name: 'Next' })).toBeEnabled());
        oem.inspect.mockResolvedValueOnce({
            schemaVersion: 1,
            deviceSerial: voyah.serial,
            status: 'unknown',
            facts: supportedFacts,
        });
        fireEvent.click(screen.getByRole('button', { name: 'Next' }));
        expect(
            await screen.findByText(i18n.t('connection.unsupportedCompatibility'))
        ).toBeVisible();
        expect(navigation.nextStep).not.toHaveBeenCalled();
        expect(install.startInstall).not.toHaveBeenCalled();
    });

    it('blocks on unreadable OEM facts', async () => {
        oem.inspect.mockRejectedValue(new Error('OEM properties unavailable'));
        connection.adb.connectedDevice = voyah;
        render(provider(<ConnectionScreen />));
        expect(await screen.findByText('OEM properties unavailable')).toBeVisible();
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
    });

    it('distinguishes unauthorized, transport error, and platform failure', async () => {
        connection.adb.unauthorizedDevice = {
            serial: 'vehicle-2',
            state: 'unauthorized',
            model: 'Voyah Dream',
            product: 'dream',
            usb: '1-3',
        };
        const view = render(provider(<ConnectionScreen />));

        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('unauthorized'));
        expect(screen.getByText(i18n.t('connection.unauthorized'))).toBeVisible();
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();

        view.unmount();
        connection.adb.unauthorizedDevice = undefined;
        connection.adb.error = 'ADB enumeration failed';
        connection.platform.error = 'Unsupported host operating system';
        render(provider(<ConnectionScreen />));

        await waitFor(() => expect(useAppStore.getState().connectionStatus).toBe('error'));
        expect(screen.getByText('ADB enumeration failed')).toBeVisible();
        expect(screen.getByText(/Unsupported host operating system/u)).toBeVisible();
        expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();
    });

    it('navigates the complete connection instruction set without passing its bounds', async () => {
        connection.adb.connectedDevice = voyah;
        render(provider(<ConnectionScreen />));
        await waitFor(() => expect(screen.getByRole('button', { name: 'Next' })).toBeEnabled());

        const previous = screen.getByRole('button', { name: 'Previous instruction' });
        const next = screen.getByRole('button', { name: 'Next instruction' });
        expect(previous).toBeDisabled();
        fireEvent.click(next);
        expect(previous).toBeEnabled();
        fireEvent.click(screen.getByRole('button', { name: 'Go to instruction 3' }));
        expect(next).toBeDisabled();
        fireEvent.click(previous);
        expect(next).toBeEnabled();
    });
});

describe('InstallScreen operation wiring', () => {
    beforeEach(async () => {
        vi.resetAllMocks();
        useAppStore.getState().reset();
        install.initializeInstall.mockResolvedValue(true);
        install.startInstall.mockResolvedValue(undefined);
        install.isInstalling = false;
        useAppStore.setState({
            connectedDevice: voyah,
            installSteps: [
                {
                    id: 'install',
                    executionKey: 'device:install',
                    label: 'Install Voboost',
                    status: 'pending',
                },
            ],
        });
        await i18n.changeLanguage('en');
    });

    afterEach(cleanup);

    it('initializes before enabling the operation and invokes the selected workflow once', async () => {
        render(provider(<InstallScreen />));
        await waitFor(() => expect(install.initializeInstall).toHaveBeenCalledOnce());

        fireEvent.click(screen.getByRole('button', { name: 'Start Installation' }));

        expect(install.startInstall).toHaveBeenCalledOnce();
        expect(navigation.nextStep).not.toHaveBeenCalled();
    });

    it('keeps a failed operation visible and wires the explicit retry', async () => {
        useAppStore.setState({
            installStatus: 'error',
            error: 'product manifest rejected',
            installSteps: [
                {
                    id: 'install',
                    executionKey: 'device:install',
                    label: 'Install Voboost',
                    status: 'error',
                    errorMessage: 'product manifest rejected',
                },
            ],
        });
        render(provider(<InstallScreen />));
        await waitFor(() => expect(install.initializeInstall).toHaveBeenCalledOnce());

        expect(screen.getAllByText('product manifest rejected').length).toBeGreaterThanOrEqual(1);
        fireEvent.click(screen.getByRole('button', { name: 'Retry' }));

        expect(install.startInstall).toHaveBeenCalledOnce();
        expect(useAppStore.getState().installLog).toContainEqual(
            expect.objectContaining({ message: 'Retrying operation...' })
        );
    });

    it('advances only after success and records the transition', async () => {
        useAppStore.setState({
            installStatus: 'success',
            installLog: [{ timestamp: '15.08.2026 21:00', level: 'info', message: 'Done' }],
            installSteps: [
                {
                    id: 'install',
                    executionKey: 'device:install',
                    label: 'Install Voboost',
                    status: 'success',
                },
            ],
        });
        render(provider(<InstallScreen />));
        await waitFor(() => expect(screen.getByRole('button', { name: 'Next' })).toBeEnabled());
        expect(screen.queryByRole('button', { name: 'View log' })).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: 'Copy Log' })).toBeVisible();

        fireEvent.click(screen.getByRole('button', { name: 'Next' }));

        expect(navigation.nextStep).toHaveBeenCalledOnce();
        expect(install.startInstall).not.toHaveBeenCalled();
        expect(useAppStore.getState().installLog).toContainEqual(
            expect.objectContaining({ message: 'Proceeding to completion screen' })
        );
    });

    it.each([
        ['restore', false, true, 'Start Restore'],
        ['uninstall', true, false, 'Start Uninstall'],
    ] as const)(
        'renders the selected %s operation instead of install',
        async (_, uninstalling, restoring, label) => {
            useAppStore.setState({ isUninstalling: uninstalling, isRestoreing: restoring });
            render(provider(<InstallScreen />));

            await waitFor(() => expect(screen.getByRole('button', { name: label })).toBeEnabled());
            fireEvent.click(screen.getByRole('button', { name: label }));
            expect(install.startInstall).toHaveBeenCalledOnce();
        }
    );

    it('renders warnings and all device-step states without treating warnings as failure', async () => {
        useAppStore.setState({
            installStatus: 'warnings',
            installSteps: [
                {
                    id: 'pending',
                    executionKey: 'pending',
                    label: 'Pending phase',
                    status: 'pending',
                },
                {
                    id: 'running',
                    executionKey: 'running',
                    label: 'Running phase',
                    status: 'running',
                },
                {
                    id: 'warning',
                    executionKey: 'warning',
                    label: 'Warning phase',
                    status: 'warning',
                    errorMessage: 'optional observation unavailable',
                },
            ],
        });
        render(provider(<InstallScreen />));

        expect(await screen.findByText('optional observation unavailable')).toBeVisible();
        expect(screen.getByText(i18n.t('install.warnings'))).toBeVisible();
        expect(screen.getByRole('button', { name: 'Next' })).toBeEnabled();
    });
});

it('retains received native milestones without showing unreceived stages', async () => {
    install.initializeInstall.mockResolvedValueOnce(true);
    useAppStore.setState({
        installStatus: 'running',
        milestone: 'restart',
        milestoneHistory: ['prepare', 'restart'],
        installSteps: [
            {
                id: 'install',
                executionKey: 'device:install',
                label: 'Install Voboost',
                status: 'running',
            },
        ],
    });
    render(provider(<InstallScreen />));
    expect(await screen.findByText(i18n.t('milestones.restart'))).toBeVisible();
    expect(screen.queryByText(i18n.t('milestones.transfer'))).toBeNull();
    expect(screen.queryByText('Applying changes on the head unit')).toBeNull();
    expect(screen.queryByText('Removing temporary files')).toBeNull();
    act(() =>
        useAppStore.setState({
            milestone: 'verify',
            milestoneHistory: ['prepare', 'restart', 'verify'],
        })
    );
    expect(screen.getByText(i18n.t('milestones.verify'))).toBeVisible();
    expect(screen.getByText(i18n.t('milestones.restart'))).toBeVisible();
    expect(screen.getAllByRole('listitem')).toHaveLength(3);
    expect(screen.getByText(i18n.t('milestones.verify'))).toHaveAttribute('aria-current', 'step');
    act(() => useAppStore.setState({ installStatus: 'success' }));
    expect(screen.getAllByRole('listitem')).toHaveLength(3);
    expect(screen.getByText(i18n.t('milestones.verify'))).not.toHaveAttribute('aria-current');
});

it('offers the same Log and Copy controls on Welcome and shows a real compact textarea', async () => {
    useAppStore.getState().reset();
    await i18n.changeLanguage('en');
    useAppStore.setState({
        installLog: [{ timestamp: '15.08.2026 21:00', level: 'info', message: 'Ready' }],
    });
    render(provider(<WelcomeScreen />));
    expect(screen.getByRole('button', { name: 'Copy Log' })).toBeVisible();
    expect(screen.queryByRole('textbox')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Log', exact: true }));
    expect(screen.getByRole('textbox', { name: 'Log' })).toHaveValue('[15.08.2026 21:00] Ready');
    expect(screen.getByRole('button', { name: 'Copy Log' })).toBeVisible();
    expect(screen.queryByRole('checkbox')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Log', exact: true }));
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getByRole('button', { name: 'Copy Log' })).toBeVisible();
});
