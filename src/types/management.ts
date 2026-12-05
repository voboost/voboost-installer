export type StartupMode = 'interface' | 'hidden' | 'none';
/** `paused`: new injection work is held by an operator request for this boot. */
export type InstalledHealth = 'healthy' | 'paused' | 'degraded' | 'unknown' | 'unrecoverable';
export type VersionRelation = 'older' | 'equal' | 'newer' | 'unknown';
export type ContentRelation = 'same' | 'different' | 'unknown';
export type DeviceOperation = 'install' | 'update' | 'restore' | 'uninstall';

export interface UninstallOutcome {
    state?: 'partial' | 'android-clean' | 'already-absent';
}

export interface CurrentOperation {
    operation: DeviceOperation;
    transactionId: string;
    bootId: string;
    rebootCount: number;
    statusSequence: number;
    phase: string;
    outcome: 'running' | 'reboot-required' | 'failed';
    errorCode: string | null;
    errorMessage: string | null;
    retryAvailable: boolean;
}

export interface LastOperation {
    operation: DeviceOperation;
    outcome: 'running' | 'reboot-required' | 'complete' | 'failed';
    phase: string;
}

export interface ManagementActions {
    startupMode: boolean;
    restore: boolean;
    logs: boolean;
    uninstall: boolean;
    upgrade: boolean;
    injectionAdmission: boolean;
}

export type StartupInspection =
    | { route: 'absent'; deviceSerial: string; installerVersion: string }
    | {
          route: 'cluster-install-pending';
          deviceSerial: string;
          installerVersion: string;
          diagnostic: string | null;
      }
    | {
          route: 'current-operation';
          deviceSerial: string;
          installerVersion: string;
          operation: CurrentOperation;
      }
    | {
          route: 'management';
          deviceSerial: string;
          installerVersion: string;
          installedVersion: string;
          versionRelation: VersionRelation;
          contentRelation: ContentRelation;
          health: Exclude<InstalledHealth, 'unknown'>;
          startupMode: StartupMode;
          daemonStatus: 'running' | 'stopped' | 'unavailable' | 'unknown';
          activeGeneration: string | null;
          lastOperation: LastOperation | null;
          actions: ManagementActions;
          diagnostic: string | null;
      }
    | {
          route: 'unknown';
          deviceSerial: string;
          installerVersion: string;
          diagnostic: string;
          logsAvailable: boolean;
      };
