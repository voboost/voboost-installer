// @vitest-environment jsdom

import { useState } from 'react';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import i18n from '../src/i18n';
import { InstructionCarousel } from '../src/components/InstructionCarousel/InstructionCarousel';
import { LogControls } from '../src/components/LogControls/LogControls';
import { WizardLayout } from '../src/components/WizardLayout/WizardLayout';
import { useAppStore } from '../src/store';

function StatefulContent() {
    const [note, setNote] = useState('');

    return (
        <>
            <InstructionCarousel
                instructions={['<h1>First instruction</h1>', '<h1>Second instruction</h1>']}
            />
            <label>
                Connection note
                <input value={note} onChange={(event) => setNote(event.target.value)} />
            </label>
        </>
    );
}

describe('WizardLayout global log', () => {
    beforeEach(async () => {
        await i18n.changeLanguage('en');
        useAppStore.getState().reset();
        useAppStore.setState({
            installLog: [{ timestamp: '', level: 'info', message: 'Connecting to vehicle' }],
        });
    });

    afterEach(cleanup);

    it('keeps the instruction page and child state when the log is opened and closed', () => {
        render(
            <WizardLayout footer={<LogControls />}>
                <StatefulContent />
            </WizardLayout>
        );
        fireEvent.click(screen.getByRole('button', { name: 'Next instruction' }));
        fireEvent.change(screen.getByRole('textbox', { name: 'Connection note' }), {
            target: { value: 'USB connected' },
        });
        expect(screen.getByRole('heading', { name: 'Second instruction' })).toBeVisible();

        fireEvent.click(screen.getByRole('button', { name: 'Log' }));
        expect(screen.getByRole('textbox', { name: 'Log' })).toBeVisible();

        fireEvent.click(screen.getByRole('button', { name: 'Log' }));
        expect(screen.getByRole('heading', { name: 'Second instruction' })).toBeVisible();
        expect(screen.getByRole('textbox', { name: 'Connection note' })).toHaveValue(
            'USB connected'
        );
        expect(screen.queryByRole('textbox', { name: 'Log' })).not.toBeInTheDocument();
    });

    it('keeps hidden content mounted and excludes it from visible and accessible controls', () => {
        render(
            <WizardLayout footer={<LogControls />}>
                <StatefulContent />
            </WizardLayout>
        );
        fireEvent.click(screen.getByRole('button', { name: 'Next instruction' }));
        const instruction = screen.getByRole('heading', { name: 'Second instruction' });
        const note = screen.getByRole('textbox', { name: 'Connection note' });
        const next = screen.getByRole('button', { name: 'Next instruction' });

        fireEvent.click(screen.getByRole('button', { name: 'Log' }));

        expect(instruction).toBeInTheDocument();
        expect(instruction).not.toBeVisible();
        expect(note).toBeInTheDocument();
        expect(note).not.toBeVisible();
        expect(next).toBeInTheDocument();
        expect(next).not.toBeVisible();
        expect(
            screen.queryByRole('heading', { name: 'Second instruction' })
        ).not.toBeInTheDocument();
        expect(screen.queryByRole('textbox', { name: 'Connection note' })).not.toBeInTheDocument();
        expect(screen.queryByRole('button', { name: 'Next instruction' })).not.toBeInTheDocument();
        expect(screen.getByRole('textbox', { name: 'Log' })).toBeVisible();
        expect(screen.getByRole('button', { name: 'Log' })).toBeVisible();
    });
});
