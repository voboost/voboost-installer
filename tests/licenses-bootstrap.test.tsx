// @vitest-environment jsdom

import React from 'react';
import { expect, it, vi } from 'vitest';
import { waitFor } from '@testing-library/react';

const bootstrap = vi.hoisted(() => ({
    render: vi.fn(),
    loadInstaller: vi.fn(),
    loadStore: vi.fn(),
    loadI18n: vi.fn(),
}));
vi.mock('react-dom/client', () => ({
    default: { createRoot: () => ({ render: bootstrap.render }) },
}));
vi.mock('../src/App', () => {
    bootstrap.loadInstaller();
    return { default: () => null };
});
vi.mock('../src/store', () => {
    bootstrap.loadStore();
    return { useAppStore: { getState: vi.fn() } };
});
vi.mock('../src/i18n', () => {
    bootstrap.loadI18n();
    return { initLanguage: vi.fn() };
});
vi.mock('../src/screens/LicensesScreen', () => ({
    LicensesScreen: () => <div>Isolated license viewer</div>,
}));

it('boots the license window without loading installer hooks or application state', async () => {
    window.history.replaceState({}, '', '/index.html?view=licenses&document=LICENSE');
    document.body.innerHTML = '<div id="root"></div>';
    await import('../src/main');
    await waitFor(() => expect(bootstrap.render).toHaveBeenCalledOnce());
    expect(bootstrap.loadInstaller).not.toHaveBeenCalled();
    expect(bootstrap.loadStore).not.toHaveBeenCalled();
    expect(bootstrap.loadI18n).not.toHaveBeenCalled();
});
