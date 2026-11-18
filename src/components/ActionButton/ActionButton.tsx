import { forwardRef } from 'react';
import { Button, type ButtonProps } from '@fluentui/react-components';
import './ActionButton.css';

export const ActionButton = forwardRef<HTMLButtonElement, ButtonProps>(
    ({ className, ...props }, ref) => (
        <Button
            size="large"
            {...props}
            className={['action-button', className].filter(Boolean).join(' ')}
            ref={ref}
        />
    )
);
ActionButton.displayName = 'ActionButton';
