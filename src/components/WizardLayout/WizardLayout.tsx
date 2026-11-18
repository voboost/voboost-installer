import { LogText } from '../LogViewer/LogText';
import React from 'react';
import './WizardLayout.css';

interface WizardLayoutProps {
    children: React.ReactNode;
    footer?: React.ReactNode;
}

import { useAppStore } from '../../store';

export function WizardLayout({ children, footer }: WizardLayoutProps) {
    const { showGlobalLog, installLog } = useAppStore();
    return (
        <div className="wizard-layout">
            <main
                className="wizard-layout__content scrollbar"
                style={showGlobalLog ? { overflow: 'hidden' } : undefined}
            >
                <div className="wizard-layout__content-inner" hidden={showGlobalLog}>
                    {children}
                </div>
                {showGlobalLog && (
                    <div className="wizard-layout__content-inner">
                        <div className="wizard-layout__log">
                            <LogText logs={installLog} />
                        </div>
                    </div>
                )}
            </main>
            {footer && <footer className="wizard-layout__footer">{footer}</footer>}
        </div>
    );
}
