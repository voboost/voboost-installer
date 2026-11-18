import { execFile } from 'node:child_process';
import { randomUUID, createHash } from 'node:crypto';
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { isEmulatorTarget, projectPath, run, waitForGuiGuard } from './client.ts';

const exec = promisify(execFile);
type CaseStatus = 'PASS' | 'FAIL' | 'SKIP';
type Case = { id: string; status: CaseStatus; elapsedMs: number; detail?: string };
type Report = { schemaVersion: 1; startedAt: string; completedAt?: string; cases: Case[] };
type Stage = { id: string; action: () => Promise<string | void>; skip?: string };
type Config = {
    port: number;
    serial: string;
    candidateCli: string;
    appExecutable: string;
    appSha256: string;
    beforeUninstallGate?: string;
    beforeRestoreGate?: string;
    candidateCliSha256: string;
    output: string;
    operationTimeoutMs?: number;
    availabilityOnly?: boolean;
    transportGate?: string;
    transportOnly?: boolean;
    resumeFromManagement?: string;
    advanceHiddenAnimations?: boolean;
};

export async function executeCases(
    stages: Stage[],
    persist: (report: Report) => Promise<void>
): Promise<Report> {
    const report: Report = { schemaVersion: 1, startedAt: new Date().toISOString(), cases: [] };
    let failed = false;
    for (const stage of stages) {
        const start = Date.now();
        if (failed || stage.skip) {
            report.cases.push({
                id: stage.id,
                status: 'SKIP',
                elapsedMs: 0,
                detail: failed
                    ? 'Previous stage failed; no further mutation is permitted'
                    : stage.skip,
            });
        } else {
            try {
                const detail = await stage.action();
                report.cases.push({
                    id: stage.id,
                    status: 'PASS',
                    elapsedMs: Date.now() - start,
                    ...(detail ? { detail } : {}),
                });
            } catch (error) {
                failed = true;
                report.cases.push({
                    id: stage.id,
                    status: 'FAIL',
                    elapsedMs: Date.now() - start,
                    detail: String(error),
                });
            }
        }
        await persist(report);
    }
    report.completedAt = new Date().toISOString();
    await persist(report);
    return report;
}

// Shared setup and synchronization are prerequisites, not acceptance cases.
export function minimalGuiStages(stages: Stage[], fixtureOnly = false): Stage[] {
    const group = (id: string, names: string[]): Stage => {
        const selected = names.map((name) => stages.find((stage) => stage.id === name));
        const unavailable = selected.find((stage) => !stage || stage.skip);
        return {
            id,
            skip: selected.some((stage) => !stage)
                ? 'Not implemented in this runner'
                : unavailable?.skip,
            action: async () => {
                for (const stage of selected) await stage!.action();
            },
        };
    };
    const unavailable = (id: string, detail: string): Stage => ({
        id,
        skip: detail,
        action: async () => {},
    });
    const notRun = 'Not selected in this fixture-only run';
    return [
        group('G01', ['russian-language-and-connection']),
        group('G09', ['transport-loss-and-reconnect-before-install']),
        ...(fixtureOnly
            ? ['G02', 'G03', 'G04', 'G05', 'G06', 'G07'].map((id) => unavailable(id, notRun))
            : [
                  group('G02', ['install-through-gui']),
                  group('G03', ['mode-hidden', 'mode-none', 'mode-interface']),
                  unavailable('G04', 'Native save/export and cancellation are not automated yet'),
                  group('G05', ['before-restore-observation-gate', 'restore-cancel', 'restore-through-gui']),
                  group('G06', [
                      'uninstall-cancel',
                      'external-observation-gate',
                      'uninstall-through-gui',
                  ]),
                  unavailable('G07', 'Requires a controlled compatible degraded installation'),
              ]),
        unavailable(
            'G08',
            'Unauthorized and unsupported parameters are not automated; see availability parameter evidence'
        ),
        unavailable('G10', 'No controlled mid-operation transport-loss recovery fixture'),
        unavailable(
            'G11',
            'Partial shared-control evidence only; theme, resize and license-menu matrix is not automated'
        ),
    ];
}

export async function ownerTransportGate(
    path: string,
    phase: 'disconnect' | 'reconnect',
    serial: string,
    timeoutMs: number
): Promise<void> {
    const nonce = randomUUID();
    const request = {
        schemaVersion: 1,
        nonce,
        phase,
        serial,
        requestedAt: new Date().toISOString(),
    };
    await writeFile(path + '.request.json', JSON.stringify(request, null, 2) + '\n');
    const deadline = Date.now() + timeoutMs;
    do {
        const response = await readFile(path + '.response.json', 'utf8')
            .then((text) => JSON.parse(text))
            .catch(() => null);
        if (response?.nonce === nonce && response?.phase === phase && response?.serial === serial) {
            if (response.completed !== true || !response.mechanism)
                throw new Error('Transport owner did not confirm the requested fixture');
            if (response.mechanism !== 'adb-transport' && response.mechanism !== 'adb-wrapper')
                throw new Error('Only an explicitly labeled ADB transport fixture is supported');
            return;
        }
        if (Date.now() >= deadline) throw new Error(`Transport owner timeout: ${phase}`);
        await new Promise((resolve) => setTimeout(resolve, 100));
    } while (true);
}

export function assertManagementResume(current: any): void {
    if (
        current.route !== 'management' ||
        current.health !== 'healthy' ||
        current.contentRelation !== 'same'
    )
        throw new Error('Resume requires a healthy exact installed management candidate');
}

export function managementResumeStages(stages: Stage[], receipt: string): Stage[] {
    const firstRemaining = stages.findIndex((stage) => stage.id === 'mode-hidden');
    if (firstRemaining < 1) throw new Error('Management resume boundary is missing');
    return stages.map((stage, index) =>
        index > 0 && index < firstRemaining
            ? {
                  ...stage,
                  skip: `Not repeated: resumed installed management; prior receipt ${receipt}`,
              }
            : stage
    );
}

export async function stableObservation<T>(
    observe: () => Promise<T>,
    fingerprint: (snapshot: T) => string,
    timeoutMs = 5000,
    pollMs = 100
): Promise<T> {
    const deadline = Date.now() + timeoutMs;
    let previous: string | undefined;
    let identical = 0;
    do {
        const snapshot = await observe();
        const value = fingerprint(snapshot);
        identical = value === previous ? identical + 1 : 1;
        if (identical >= 3) return snapshot;
        previous = value;
        await new Promise((resolve) => setTimeout(resolve, pollMs));
    } while (Date.now() < deadline);
    throw new Error('GUI layout did not stabilize before capture');
}

export function captureFingerprint(snapshot: any): string {
    return JSON.stringify(
        snapshot.nodes.map((node: any) => [
            node.role,
            node.tag === 'main' ? null : node.name,
            node.bounds,
            node.pressed,
            node.checked,
            node.enabled,
            node.busy,
        ])
    );
}

export function captureTimingStatus(
    advanceHiddenAnimations: boolean | undefined,
    renderBarrier: any
): string {
    if (advanceHiddenAnimations) return 'NOT_ACCEPTED_ANIMATION_TIME_ADVANCED';
    if (renderBarrier?.visibility && renderBarrier.visibility !== 'visible')
        return 'NOT_ACCEPTED_BACKGROUND_TIMING';
    if (renderBarrier?.settled !== true || renderBarrier?.visibility !== 'visible')
        return 'NOT_ACCEPTED_RENDER_TIMING_UNCONFIRMED';
    return 'REVIEW_REQUIRED';
}

export function assertInstallMilestones(snapshot: any, names: Set<string>): string[] {
    const labels = snapshot.nodes
        .filter((node: any) => node.tag === 'li' && names.has(node.name.trim()))
        .map((node: any) => node.name.trim());
    if (new Set(labels).size < 2)
        throw new Error('Installation completion is missing accumulated milestones');
    return labels;
}

export function assertLogControls(snapshot: any): void {
    const controls = snapshot.nodes.filter((node: any) => node.role === 'button');
    const toggles = controls.filter((node: any) => ['Лог', 'Log'].includes(node.name));
    const copies = controls.filter((node: any) =>
        ['Копировать лог', 'Copy Log'].includes(node.name)
    );
    if (toggles.length !== 1 || copies.length !== 1)
        throw new Error('Expected one Log toggle and one Copy Log button');
    const log = toggles[0].bounds;
    const copy = copies[0].bounds;
    if (
        !log ||
        !copy ||
        Math.abs(copy.width - 40) > 1 ||
        Math.abs(copy.height - 40) > 1 ||
        Math.abs(copy.x - (log.x + log.width + 4)) > 1 ||
        Math.abs(copy.y + copy.height / 2 - (log.y + log.height / 2)) > 1
    )
        throw new Error('Copy Log must be a 40px icon button immediately beside Log');
}

export async function scenario(config: Config): Promise<Report> {
    const output = await projectPath(config.output);
    if (
        config.resumeFromManagement &&
        (await projectPath(config.resumeFromManagement)) === resolve(output, 'report.json')
    )
        throw new Error('Resume output must preserve the prior report in a separate directory');
    await mkdir(output, { recursive: true });
    const captures: {
        caseId: string;
        tree: string;
        screenshot: string;
        uiStable?: boolean;
        renderBarrier?: unknown;
        visualStatus: string;
        timingStatus: string;
    }[] = [];
    let currentStage = '';
    let candidateCli = '';
    let appExecutable = '';
    const animationReceipts: unknown[] = [];
    const ui = async (actions: Parameters<typeof run>[0]['actions']) => {
        if (process.env.VOBOOST_GUI_TRACE === '1')
            console.error('GUI ACTIONS ' + JSON.stringify({ caseId: currentStage, actions }));
        const result = await run({
            port: config.port,
            actions,
            serial: config.serial,
            advanceHiddenAnimations: config.advanceHiddenAnimations,
        });
        if (result.animationAdvances.length) {
            animationReceipts.push(
                ...result.animationAdvances.map((receipt) => ({
                    caseId: currentStage,
                    at: new Date().toISOString(),
                    receipt,
                }))
            );
            await writeFile(
                resolve(output, 'animation-advances.json'),
                JSON.stringify(
                    { animationAcceptance: false, receipts: animationReceipts },
                    null,
                    2
                ) + '\n'
            );
        }
        return result;
    };
    const milestoneNames = new Set<string>();
    const locales: Record<string, any> = {};
    for (const locale of ['en', 'ru']) {
        const strings = JSON.parse(
            await readFile(new URL(`../../src/i18n/${locale}.json`, import.meta.url), 'utf8')
        );
        locales[locale] = strings;
        for (const label of Object.values(strings.milestones)) milestoneNames.add(String(label));
    }
    const milestoneObservations: unknown[] = [];
    let lastMilestone = '';
    const tree = async () => {
        const snapshot = (await ui([{ op: 'tree' }])).results[0].value as any;
        const labels = snapshot.nodes
            .filter((node: any) => milestoneNames.has(node.name.trim()))
            .map((node: any) => node.name.trim());
        const value = labels.join('|');
        if (value && value !== lastMilestone) {
            milestoneObservations.push({
                caseId: currentStage,
                at: new Date().toISOString(),
                labels,
            });
            await writeFile(
                resolve(output, 'milestone-observations.json'),
                JSON.stringify(milestoneObservations, null, 2) + '\n'
            );
        }
        lastMilestone = value;
        return snapshot;
    };
    const waitTree = async (predicate: (snapshot: any) => boolean, detail: string) => {
        const deadline = Date.now() + (config.operationTimeoutMs ?? 600_000);
        let last;
        do {
            last = await tree();
            const admissionError = last.nodes.find((node: any) =>
                /^(Connection error or unrecognized device|Unrecognized device:|Multiple authorized devices connected|Ошибка подключения)/.test(
                    node.name
                )
            );
            if (admissionError)
                throw new Error(`Visible device admission failure: ${admissionError.name}`);
            if (predicate(last)) return last;
            if (Date.now() >= deadline) throw new Error(`Timed out waiting for ${detail}`);
            await new Promise((resolve) => setTimeout(resolve, 200));
        } while (true);
    };
    const waitButton = (name: string) =>
        waitTree(
            (s) => s.nodes.some((n: any) => n.role === 'button' && n.name === name && n.enabled),
            `enabled ${name}`
        );
    const capture = async (name: string) => {
        if (
            (config.transportOnly || config.availabilityOnly) &&
            !/^(transport-|no-device-|failure-)/.test(name)
        )
            return;
        const fingerprint = captureFingerprint;
        for (let attempt = 1; attempt <= 3; attempt++) {
            const suffix = attempt === 1 ? name : `${name}-attempt-${attempt}`;
            const before = await stableObservation(tree, fingerprint);
            const result = await ui([
                { op: 'settle' },
                { op: 'tree', path: resolve(output, suffix + '.json') },
                { op: 'screenshot', path: resolve(output, suffix + '.png') },
            ]);
            const after = await tree();
            const captured = result.results[1].value;
            const uiStable =
                fingerprint(before) === fingerprint(captured) &&
                fingerprint(captured) === fingerprint(after);
            const evidence = {
                caseId: currentStage,
                tree: resolve(output, suffix + '.json'),
                screenshot: resolve(output, suffix + '.png'),
                uiStable,
                renderBarrier: result.results[0].value,
                timingStatus: captureTimingStatus(
                    config.advanceHiddenAnimations,
                    result.results[0].value
                ),
                visualStatus: config.advanceHiddenAnimations
                    ? 'NOT_ACCEPTED_ANIMATION_TIME_ADVANCED'
                    : 'REVIEW_REQUIRED',
            };
            captures.push(evidence);
            await writeFile(
                resolve(output, suffix + '.capture.json'),
                JSON.stringify(evidence, null, 2) + '\n'
            );
            if (uiStable) return;
        }
        throw new Error(
            'UI changed during all three captures; images are not accepted as stable visual evidence'
        );
    };
    const click = async (role: string, name: string) => {
        await ui([{ op: 'click', target: { role, name } }]);
    };
    const wait = async (
        selector: string,
        predicate: 'visible' | 'absent' | 'enabled' | 'text' = 'visible',
        text?: string,
        timeoutMs = config.operationTimeoutMs ?? 600_000
    ) => {
        try {
            await ui([
                {
                    op: 'wait',
                    selector,
                    predicate,
                    text,
                    timeoutMs,
                    failureSelector: '[data-operation-result="error"]',
                },
            ]);
        } catch (error) {
            await capture('failure-' + currentStage).catch(() => {});
            throw error;
        }
    };
    const status = async () => {
        const result = await exec(candidateCli, ['--status', '--device-serial', config.serial], {
            timeout: 120_000,
            maxBuffer: 8 * 1024 * 1024,
        });
        const last = result.stdout.split('\n').findLast((line) => line.trim().startsWith('{'));
        if (!last) throw new Error('Read-only candidate CLI produced no JSON status');
        const value = JSON.parse(last);
        if (value.deviceSerial && value.deviceSerial !== config.serial)
            throw new Error('Read-only status selected a different device');
        return value;
    };
    const assertBusy = async (names: string[]) => {
        const snapshot = await tree();
        const inDialog = (node: any) => {
            let parent = node.parent;
            while (parent !== null && parent !== undefined) {
                const ancestor = snapshot.nodes[parent];
                if (ancestor?.role === 'dialog') return true;
                parent = ancestor?.parent;
            }
            return false;
        };
        const controls = snapshot.nodes.filter(
            (node: any) => node.role === 'button' && names.includes(node.name) && !inDialog(node)
        );
        if (controls.length < names.length || controls.some((node: any) => node.enabled))
            throw new Error('Operation did not disable all required mutation/navigation controls');
        return controls.map((node: any) => ({ name: node.name, enabled: node.enabled }));
    };
    const receiptCount = (text: string) =>
        text.split('\n').filter((line) => {
            const start = line.indexOf('{');
            if (start < 0) return false;
            try {
                const value = JSON.parse(line.slice(start));
                return typeof value.step === 'string' && typeof value.result === 'string';
            } catch {
                return false;
            }
        }).length;
    const logRoundtrip = async (prefix: string, restoredSelector?: string) => {
        const before = await tree();
        const button = before.nodes.find(
            (node: any) => node.role === 'button' && ['Лог', 'Log'].includes(node.name)
        );
        if (!button) throw new Error('Log toggle is missing');
        if (button.pressed === 'true') await click('button', button.name);
        assertLogControls(await tree());
        await capture(prefix + '-log-off');
        await click('button', button.name);
        await capture(prefix + '-log-on');
        const after = await tree();
        assertLogControls(after);
        if (
            !after.nodes.some(
                (node: any) =>
                    node.role === 'button' && node.name === button.name && node.pressed === 'true'
            )
        )
            throw new Error('Log toggle did not become pressed');
        if (
            after.nodes.some(
                (node: any) =>
                    node.role === 'checkbox' &&
                    ['Полная диагностика', 'Full diagnostic details'].includes(node.name)
            )
        )
            throw new Error('Unexpected full diagnostics checkbox');
        const compact = after.nodes.find((node: any) => node.tag === 'textarea');
        if (!compact) throw new Error('Rendered compact log textarea is missing');
        if (receiptCount(compact.value ?? '') !== 0)
            throw new Error('Compact log still exposes raw structured receipts');
        if (prefix === 'complete-ru' && !/receipt:.* · /u.test(compact.value ?? ''))
            throw new Error('Compact log is missing readable backend receipt summaries');
        await click('button', button.name);
        await waitTree(
            (snapshot) => snapshot.nodes.some(
                (node: any) => node.role === 'button' && node.name === button.name && node.pressed === 'false'
            ) && !snapshot.nodes.some((node: any) => node.tag === 'textarea'),
            'log closed and original screen restored'
        );
        if (restoredSelector) await wait(restoredSelector, 'visible', undefined, 5000);
    };
    const selectLanguage = async (name: 'English' | 'Русский') => {
        const snapshot = await tree();
        const language = snapshot.nodes.find(
            (node: any) => node.role === 'button' && ['English', 'Русский'].includes(node.name)
        );
        if (!language) throw new Error('Language button is missing');
        if (language.name !== name) {
            await click('button', language.name);
            const menu = await tree();
            const option = menu.nodes.find(
                (node: any) => ['option', 'menuitem'].includes(node.role) && node.name === name
            );
            if (!option) throw new Error('Language option is missing');
            await click(option.role, name);
        }
        await wait('.welcome-screen__root');
    };
    const mode = async (value: 'hidden' | 'none' | 'interface') => {
        const version = (snapshot: any) => {
            const label = snapshot.nodes.find(
                (node: any) =>
                    node.tag === 'dt' && node.name === locales.ru.management.installedVersion
            );
            const node =
                label &&
                snapshot.nodes.find(
                    (node: any) =>
                        node.tag === 'dd' &&
                        node.index > label.index &&
                        node.parent === label.parent
                );
            if (!node) throw new Error('Installed version fact is missing');
            return { name: node.name, bounds: node.bounds };
        };
        // Refresh the baseline after an external reboot. A stale startup
        // warning disappearing is not movement caused by the result toast.
        await click('button', locales.ru.inspection.retry);
        await wait('.management-screen__content > .fui-MessageBar', 'absent');
        await waitTree(
            (snapshot) => snapshot.nodes.some(
                (node: any) => node.tag === 'dd' && node.name === locales.ru.management.healthValues.healthy
            ),
            'healthy management baseline before startup-mode action'
        );
        const fingerprint = (snapshot: any) => JSON.stringify(version(snapshot));
        const before = version(await stableObservation(tree, fingerprint));
        await click('button', locales.ru.management.startupMode);
        const snapshot = await tree();
        const options = snapshot.nodes.filter(
            (node: any) =>
                ['option', 'menuitem'].includes(node.role) &&
                node.name === locales.ru.management.modes[value]
        );
        if (options.length !== 1) throw new Error('Startup mode option is missing or ambiguous');
        await click(options[0].role, options[0].name);
        await click('button', locales.ru.management.applyMode);
        await wait('.management-screen__content[aria-busy="false"]');
        await wait('[data-operation-result="success"]');
        const after = version(await stableObservation(tree, fingerprint));
        const unchanged =
            before.name === after.name &&
            ['x', 'y', 'width', 'height'].every(
                (key) => Math.abs(before.bounds[key] - after.bounds[key]) <= 0.5
            );
        await writeFile(
            resolve(output, `mode-${value}-layout.json`),
            JSON.stringify(
                { caseId: currentStage, before, after, toastSeen: true, unchanged },
                null,
                2
            ) + '\n'
        );
        if (!unchanged) throw new Error('Operation toast moved the installed version fact');
        const current = await status();
        if (current.startupMode !== value || current.health !== 'healthy')
            throw new Error('Startup mode was not independently confirmed');
        await capture('mode-' + value);
    };
    const observationGate = async (configuredPath?: string) => {
        if (!configuredPath) return;
        const gate = await projectPath(configuredPath);
        const deadline = Date.now() + (config.operationTimeoutMs ?? 600_000);
        do {
            const signal = await readFile(gate, 'utf8')
                .then((text) => JSON.parse(text))
                .catch(() => null);
            if (signal?.continue === true) return 'External owner released the observation gate';
            if (Date.now() > deadline) throw new Error('External observation gate was not released');
            await new Promise((resolve) => setTimeout(resolve, 100));
        } while (true);
    };
    const stages: Stage[] = [
        {
            id: config.resumeFromManagement
                ? 'guard-and-installed-management-resume'
                : config.availabilityOnly
                  ? 'guard-and-availability-fixture'
                  : 'guard-and-clean-baseline',
            action: async () => {
                if (!isEmulatorTarget(config.serial))
                    throw new Error('An exact emulator target is required');
                if (config.serial.startsWith('127.') && !config.transportOnly)
                    throw new Error('Loopback aliases require transportOnly');
                if (config.transportOnly && !config.transportGate)
                    throw new Error('transportOnly requires transportGate');
                if (
                    config.resumeFromManagement &&
                    (config.availabilityOnly || config.transportOnly)
                )
                    throw new Error(
                        'Management resume cannot be combined with fixture-only scenarios'
                    );
                candidateCli = await projectPath(config.candidateCli);
                if (!/^[a-f0-9]{64}$/.test(config.candidateCliSha256))
                    throw new Error('Candidate CLI SHA256 is required');
                const hash = createHash('sha256')
                    .update(await readFile(candidateCli))
                    .digest('hex');
                if (hash !== config.candidateCliSha256)
                    throw new Error('Candidate CLI differs from the configured candidate');
                appExecutable = await projectPath(config.appExecutable);
                if (
                    createHash('sha256')
                        .update(await readFile(appExecutable))
                        .digest('hex') !== config.appSha256
                )
                    throw new Error('Diagnostic GUI executable differs from its configured hash');
                await waitForGuiGuard(() => ui([{ op: 'guard', serial: config.serial }]));
                if (config.resumeFromManagement) {
                    const receipt = await projectPath(config.resumeFromManagement);
                    const previous = JSON.parse(await readFile(receipt, 'utf8'));
                    if (
                        previous.target?.serial !== config.serial ||
                        previous.target?.candidateCliSha256 !== config.candidateCliSha256 ||
                        !previous.captures?.some(
                            (item: any) =>
                                ['install-through-gui', 'G02'].includes(item.caseId) &&
                                /install-complete\.json$/.test(item.tree)
                        )
                    )
                        throw new Error(
                            'Resume receipt does not identify this installed candidate and completed installation'
                        );
                    assertManagementResume(await status());
                    await wait('.management-screen');
                    await capture('management-resume');
                    return `Validated installed candidate; previous installation receipt ${receipt}`;
                }
                if (!config.availabilityOnly) {
                    const current = await status();
                    if (current.route !== 'absent')
                        throw new Error(
                            'Cycle requires a clean absent baseline; remove old candidate through GUI first'
                        );
                }
                await wait('.welcome-screen__root');
            },
        },
        {
            id: 'russian-language-and-connection',
            action: async () => {
                if (!config.transportOnly && !config.availabilityOnly) {
                    await selectLanguage('English');
                    await capture('welcome-en');
                }
                await selectLanguage('Русский');
                await capture('welcome-ru');
                await click('button', locales.ru.welcome.button);
                await waitTree(
                    (s) => s.nodes.some((n: any) => n.name === 'Подключение к автомобилю'),
                    'connection screen'
                );
                await wait('.instruction-carousel');
                await capture('connection-ru');
                await click('button', 'Next instruction');
                await wait('.connection-ports');
                await capture('connection-ports-ru');
                await click('button', 'Next instruction');
                await wait('.connection-system');
                await capture('connection-version-ru');
                await click('button', 'Previous instruction');
                await click('button', 'Previous instruction');
            },
        },
        {
            id: 'transport-loss-and-reconnect-before-install',
            skip: config.transportGate
                ? undefined
                : 'No external owner transport fixture configured',
            action: async () => {
                const gate = await projectPath(config.transportGate!);
                await waitButton('Далее');
                await ownerTransportGate(
                    gate,
                    'disconnect',
                    config.serial,
                    config.operationTimeoutMs ?? 120_000
                );
                await waitTree((s) => {
                    const next = s.nodes.find(
                        (n: any) => n.role === 'button' && n.name === 'Далее'
                    );
                    return (
                        next &&
                        !next.enabled &&
                        s.nodes.some((n: any) =>
                            Object.values(locales).some(
                                (strings: any) => n.name === strings.connection.searching
                            )
                        )
                    );
                }, 'visible disconnected transport and disabled Next');
                await logRoundtrip('transport-disconnected');
                await ownerTransportGate(
                    gate,
                    'reconnect',
                    config.serial,
                    config.operationTimeoutMs ?? 120_000
                );
                await waitButton('Далее');
                await capture('transport-reconnected');
                return 'ADB transport fixture only; physical USB and mid-operation interruption are not represented';
            },
        },
        {
            id: 'install-through-gui',
            action: async () => {
                await waitButton('Далее');
                await click('button', 'Далее');
                await waitButton('Начать установку');
                await capture('install-ready');
                await click('button', 'Начать установку');
                await assertBusy(['Назад', 'Начать установку']);
                await logRoundtrip('install-running');
                await waitButton('Далее');
                assertInstallMilestones(await tree(), milestoneNames);
                await capture('install-complete');
                await click('button', 'Далее');
                await waitButton('Завершить');
                await capture('finish-ready');
                await click('button', 'Завершить').catch(() => {});
                const serverAvailable = async () =>
                    fetch(`http://127.0.0.1:${config.port}/status`, {
                        signal: AbortSignal.timeout(1000),
                    })
                        .then((r) => r.ok)
                        .catch(() => false);
                const exitDeadline = Date.now() + 120_000;
                while (await serverAvailable()) {
                    if (Date.now() > exitDeadline)
                        throw new Error('GUI Finish did not close the diagnostic app');
                    await new Promise((resolve) => setTimeout(resolve, 100));
                }
                if (process.platform !== 'darwin')
                    throw new Error('Automatic diagnostic app relaunch currently requires macOS');
                const appBundle = dirname(dirname(dirname(appExecutable)));
                if (!appBundle.endsWith('.app'))
                    throw new Error('Expected a diagnostic .app executable path');
                await exec('/usr/bin/open', [
                    '-g',
                    '-n',
                    '--env',
                    `VOBOOST_GUI_TEST_SERIAL=${config.serial}`,
                    '--env',
                    `TAURI_WEBDRIVER_PORT=${config.port}`,
                    ...(process.env.ADB_SERVER_SOCKET
                        ? ['--env', `ADB_SERVER_SOCKET=${process.env.ADB_SERVER_SOCKET}`]
                        : []),
                    appBundle,
                ]);
                const startDeadline = Date.now() + 120_000;
                while (!(await serverAvailable())) {
                    if (Date.now() > startDeadline)
                        throw new Error(
                            'Diagnostic app did not expose its loopback test transport after relaunch'
                        );
                    await new Promise((resolve) => setTimeout(resolve, 100));
                }
                await waitForGuiGuard(() => ui([{ op: 'guard', serial: config.serial }]));
                await wait('.management-screen');
                const current = await status();
                if (current.health !== 'healthy' || current.contentRelation !== 'same')
                    throw new Error('Installed candidate is not healthy and exact');
                await capture('management-reopened');
                await logRoundtrip('management-ru');
            },
        },
        { id: 'mode-hidden', action: () => mode('hidden') },
        { id: 'mode-none', action: () => mode('none') },
        { id: 'mode-interface', action: () => mode('interface') },
        {
            id: 'before-restore-observation-gate',
            action: () => observationGate(config.beforeRestoreGate),
        },
        {
            id: 'restore-cancel',
            action: async () => {
                await click('button', locales.ru.common.restore);
                await wait('[role="dialog"]');
                await capture('restore-dialog');
                await click('button', 'Отмена');
                await wait('[role="dialog"]', 'absent');
                if ((await status()).route !== 'management')
                    throw new Error('Restore cancellation changed installation');
            },
        },
        {
            id: 'restore-through-gui',
            action: async () => {
                await click('button', locales.ru.common.restore);
                await wait('[role="dialog"]');
                await ui([{ op: 'click', selector: '[role="dialog"] button:last-of-type' }]);
                await assertBusy([locales.ru.common.uninstall, locales.ru.common.restore]);
                await capture('restore-started');
                await waitTree(
                    (snapshot) => snapshot.nodes.some((node: any) => node.busy === 'false'),
                    'management operation completion'
                );
                const current = await status();
                if (
                    current.route !== 'management' ||
                    current.health !== 'healthy' ||
                    current.contentRelation !== 'same'
                )
                    throw new Error(
                        'GUI restore did not independently produce a healthy exact installation'
                    );
                const snapshot = await tree();
                if (
                    !snapshot.nodes.some(
                        (n: any) => n.name === locales.ru.management.results.restore
                    )
                )
                    throw new Error('GUI restore did not show its successful completion');
                await capture('restore-complete');
            },
        },
        {
            id: 'uninstall-cancel',
            action: async () => {
                await click('button', 'Удалить');
                await wait('[role="dialog"]');
                await capture('uninstall-dialog');
                await click('button', 'Отмена');
                await wait('[role="dialog"]', 'absent');
                if ((await status()).route !== 'management')
                    throw new Error('Cancel changed installation');
            },
        },
        {
            id: 'external-observation-gate',
            action: async () => {
                return observationGate(config.beforeUninstallGate);
            },
        },
        {
            id: 'uninstall-through-gui',
            action: async () => {
                await click('button', 'Удалить');
                await wait('[role="dialog"]');
                await ui([{ op: 'click', selector: '[role="dialog"] button:last-of-type' }]);
                await assertBusy([locales.ru.common.uninstall, locales.ru.common.restore]);
                await logRoundtrip('uninstall-running');
                await wait('.welcome-screen__root');
                if ((await status()).route !== 'absent')
                    throw new Error('Uninstall absence not confirmed');
                await capture('removed');
            },
        },
        {
            id: 'no-device',
            skip: 'External Voyemu owner must stop or disconnect the assigned emulator and run the dedicated availability case',
            action: async () => {},
        },
    ];
    const selectedStages = config.transportOnly
        ? stages.slice(
              0,
              stages.findIndex((stage) => stage.id === 'install-through-gui')
          )
        : config.availabilityOnly
          ? [
                ...stages.slice(0, 2),
                {
                    id: 'no-device',
                    action: async () => {
                        await waitTree(
                            (s) =>
                                s.nodes.some((n: any) =>
                                    Object.values(locales).some(
                                        (strings: any) => n.name === strings.connection.searching
                                    )
                                ),
                            'absent device connection status'
                        );
                        const snapshot = await tree();
                        const next = snapshot.nodes.find(
                            (n: any) => n.role === 'button' && n.name === 'Далее'
                        );
                        if (!next || next.enabled)
                            throw new Error('No-device fixture did not disable Next');
                        await logRoundtrip('no-device-ru');
                        return 'External owner supplied emulator unavailable fixture; physical USB was not tested';
                    },
                },
            ]
          : stages;
    const resumedStages = config.resumeFromManagement
        ? managementResumeStages(selectedStages, config.resumeFromManagement)
        : selectedStages;
    const prerequisite = resumedStages[0];
    const prepared = await executeCases([prerequisite], async () => {});
    let cases = minimalGuiStages(
        resumedStages,
        !!(config.transportOnly || config.availabilityOnly)
    );
    if (prepared.cases[0].status !== 'PASS') {
        cases = cases.map((stage) => ({
            ...stage,
            skip: 'Prerequisite failed; no UI mutation permitted',
        }));
    }
    // Availability fixture is one parameter, not a complete G08 pass.
    let availability: Case[] = [];
    if (prepared.cases[0].status === 'PASS' && config.availabilityOnly) {
        currentStage = 'G08';
        availability = (await executeCases(resumedStages.slice(1), async () => {})).cases;
        cases = cases.map((stage) => ({
            ...stage,
            skip: 'Availability-only parameter run; see parameter evidence',
        }));
    }
    const ownedStages = cases.map((stage) => ({
        ...stage,
        action: async () => {
            currentStage = stage.id;
            return stage.action();
        },
    }));
    const report = await executeCases(ownedStages, async (report) => {
        const nextReport = resolve(output, 'report.json.next');
        await writeFile(
            nextReport,
            JSON.stringify(
                {
                    ...report,
                    prerequisites: prepared.cases,
                    parameters: { G08: availability },
                    target: {
                        serial: config.serial,
                        port: config.port,
                        candidateCliSha256: config.candidateCliSha256,
                    },
                    captures,
                },
                null,
                2
            ) + '\n'
        );
        await rename(nextReport, resolve(output, 'report.json'));
    });
    if (prepared.cases[0].status === 'FAIL' || availability.some((item) => item.status === 'FAIL'))
        throw new Error('GUI prerequisite or availability parameter failed; see report.json');
    return report;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const configPath = process.argv[2];
    if (!configPath) throw new Error('Usage: node tools/gui/scenario.ts PROJECT_CONFIG.json');
    const config = JSON.parse(await readFile(await projectPath(configPath), 'utf8'));
    const report = await scenario(config);
    console.log(JSON.stringify(report, null, 2));
    if (report.cases.some((item) => item.status === 'FAIL')) process.exitCode = 1;
}
