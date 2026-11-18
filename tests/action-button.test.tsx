// @vitest-environment jsdom

import { readFileSync } from 'node:fs';
import { createRef } from 'react';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { ActionButton } from '../src/components/ActionButton/ActionButton';

afterEach(cleanup);

it('keeps the shared sizing class together with caller props and ref', () => {
    const ref = createRef<HTMLButtonElement>();
    render(
        <ActionButton ref={ref} className="custom" disabled>
            Восстановить после обновления прошивки
        </ActionButton>
    );
    const button = screen.getByRole('button');
    expect(button).toHaveClass('action-button', 'custom');
    expect(button).toBeDisabled();
    expect(ref.current).toBe(button);
});

it('reserves content width instead of shrinking or wrapping translated button labels', () => {
    const css = readFileSync('src/components/ActionButton/ActionButton.css', 'utf8');
    const style = document.createElement('style');
    style.textContent = css;
    document.head.appendChild(style);
    try {
        render(<ActionButton>Восстановить после обновления прошивки</ActionButton>);
        const computed = getComputedStyle(screen.getByRole('button'));
        expect(computed.whiteSpace).toBe('nowrap');
        expect(computed.width).toBe('max-content');
        expect(computed.minWidth).toBe('96px');
        expect(computed.flexShrink).toBe('0');
    } finally {
        style.remove();
    }
});
