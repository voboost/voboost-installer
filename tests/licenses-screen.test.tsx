// @vitest-environment jsdom

import React from 'react';
import fs from 'node:fs';
import path from 'node:path';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { MAC_LICENSE_NAMES } from '../src/build/readable-licenses';
import { LicensesScreen } from '../src/screens/LicensesScreen';
import { licenseText } from '../src/utils/licenseText';

const backend = vi.hoisted(() => ({
    readLicenseDocument: vi.fn<(name: string) => Promise<string>>(),
}));
vi.mock('../src/services/licenses', () => backend);

const packagedNames = MAC_LICENSE_NAMES.filter((name) => name !== 'LICENSE.ru.md');
const notices = new Map(
    packagedNames.map((name) => [
        name,
        fs.readFileSync(
            path.resolve(import.meta.dirname, '../src-tauri/resources', 'licenses', name),
            'utf8'
        ),
    ])
);

describe('LicensesScreen', () => {
    beforeEach(() => {
        backend.readLicenseDocument
            .mockReset()
            .mockImplementation(async (name) => notices.get(name) ?? '');
        vi.mocked(invoke).mockClear();
    });

    afterEach(() => cleanup());

    it('renders every current packaged macOS notice completely and only requests license data', async () => {
        const { rerender } = render(<LicensesScreen name={packagedNames[0]} />);
        const region = screen.getByRole('region', { name: 'Full license document' });
        expect(packagedNames).toHaveLength(12);
        expect(packagedNames).toContain('installer-native-adb-NOTICES.txt');
        expect(packagedNames).not.toContain('ADB-LICENSE.txt');
        expect(packagedNames).not.toContain('LICENSE.ru.md');

        for (const name of packagedNames) {
            rerender(<LicensesScreen name={name} />);
            await waitFor(() => expect(region).toHaveAttribute('aria-busy', 'false'));
            const raw = notices.get(name)!;
            if (name.endsWith('.html')) {
                const expected = new DOMParser().parseFromString(raw, 'text/html').body
                    .textContent!;
                expect(region.textContent!.replace(/\s+/gu, ' ').trim()).toBe(
                    expected.replace(/\s+/gu, ' ').trim()
                );
                expect(region).toHaveTextContent('Copyright notices for The Rust Standard Library');
            } else {
                expect(region.textContent).toBe(raw);
            }
        }
        expect(backend.readLicenseDocument.mock.calls.map(([name]) => name)).toEqual(packagedNames);
        expect(invoke).not.toHaveBeenCalled();
        expect(screen.queryByRole('combobox')).not.toBeInTheDocument();
        expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
        expect(screen.queryByRole('searchbox')).not.toBeInTheDocument();
        expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
        expect(region.querySelector('mark')).not.toBeInTheDocument();
    });

    it('ignores an obsolete document response and shows a bounded read failure', async () => {
        let finishFirst!: (text: string) => void;
        backend.readLicenseDocument.mockImplementation((name) =>
            name === 'LICENSE'
                ? new Promise((resolve) => {
                      finishFirst = resolve;
                  })
                : Promise.resolve('ADB license body\n')
        );
        const { rerender } = render(<LicensesScreen name="LICENSE" />);
        await waitFor(() => expect(backend.readLicenseDocument).toHaveBeenCalledWith('LICENSE'));
        rerender(<LicensesScreen name="installer-native-adb-NOTICES.txt" />);
        const region = screen.getByRole('region', { name: 'Full license document' });
        await waitFor(() => expect(region.textContent).toBe('ADB license body\n'));
        finishFirst('obsolete');
        await waitFor(() => expect(region.textContent).toBe('ADB license body\n'));
        backend.readLicenseDocument.mockRejectedValue(new Error('untrusted details'));
        rerender(<LicensesScreen name="LICENSE" />);
        expect(await screen.findByRole('alert')).toHaveTextContent(
            'Unable to read the packaged license document.'
        );
        expect(screen.getByRole('alert')).not.toHaveTextContent('untrusted details');
        expect(region.textContent).toBe('');
    });
});

describe('license text', () => {
    it('preserves text bytes and readable HTML terms', () => {
        expect(licenseText('LICENSE', 'A\n\nB\n')).toBe('A\n\nB\n');
        const text = licenseText(
            'notices.html',
            '<html><head><title>hidden</title><style>hidden</style></head><body><h1>Terms</h1><p>Copyright &copy; Author<br>Full <b>terms</b>.</p><script>hidden()</script></body></html>'
        );
        expect(text.replace(/\s+/gu, ' ').trim()).toBe('Terms Copyright © Author Full terms.');
    });
});
