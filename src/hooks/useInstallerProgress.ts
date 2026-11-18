import { useEffect } from 'react';
import { listen } from '@tauri-apps/api/event';
import { useAppStore } from '../store';

type ProgressEntry = {
    level: string;
    message: string;
    timestamp?: string;
    sequence?: number;
    source?: { kind: string; id?: string };
    component?: string;
    fields?: Record<string, string>;
};

export function useInstallerProgress() {
    useEffect(() => {
        let disposed = false;
        let stop: (() => void) | undefined;
        void listen<ProgressEntry>('installer-progress', ({ payload }) => {
            if (
                disposed ||
                !payload ||
                typeof payload.message !== 'string' ||
                typeof payload.level !== 'string'
            )
                return;
            const level = payload.level.toLowerCase();
            if (level === 'milestone') {
                const state = useAppStore.getState();
                if (
                    state.installStatus === 'running' &&
                    ['prepare', 'transfer', 'apply', 'restart', 'verify', 'cleanup'].includes(
                        payload.message
                    )
                ) {
                    useAppStore.setState({
                        milestone: payload.message,
                        milestoneHistory:
                            state.milestoneHistory.at(-1) === payload.message
                                ? state.milestoneHistory
                                : [...state.milestoneHistory, payload.message],
                    });
                }
                return;
            }
            if (level === 'debug' || level === 'info' || level === 'error' || level === 'success') {
                useAppStore.getState().addLogEntry({ ...payload, level, message: payload.message });
            }
        })
            .then((unlisten) => {
                if (disposed) unlisten();
                else stop = unlisten;
            })
            .catch(() => {
                // A browser preview has no native event transport.
            });
        return () => {
            disposed = true;
            stop?.();
        };
    }, []);
}
