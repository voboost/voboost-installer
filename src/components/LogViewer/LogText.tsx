import { useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import type { LogEntry } from '../../store/types';
import { formatLogs } from './logPresentation';
import './LogText.css';

export function LogText({ logs }: { logs: LogEntry[] }) {
    const { t } = useTranslation();
    const ref = useRef<HTMLTextAreaElement>(null);
    useEffect(() => {
        if (ref.current) ref.current.scrollTop = ref.current.scrollHeight;
    }, [logs]);
    return (
        <div className="log-text">
            <textarea
                ref={ref}
                className="log-text__textarea scrollbar"
                value={formatLogs(logs)}
                readOnly
                aria-label={t('common.log')}
            />
        </div>
    );
}
