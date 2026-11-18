import { isEmulatorTarget } from './client.ts';
import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { resolve } from 'node:path';
import {
    executeCases,
    minimalGuiStages,
    stableObservation,
    ownerTransportGate,
    assertManagementResume,
    managementResumeStages,
    captureFingerprint,
    captureTimingStatus,
    assertInstallMilestones,
} from './scenario.ts';

test('a failed stage persists a report and prevents the next mutation', async () => {
    const mutations: string[] = [];
    const durable: unknown[] = [];
    const report = await executeCases(
        [
            {
                id: 'preflight',
                action: async () => {
                    mutations.push('preflight');
                },
            },
            {
                id: 'install',
                action: async () => {
                    mutations.push('install');
                    throw new Error('transport lost');
                },
            },
            {
                id: 'change-mode',
                action: async () => {
                    mutations.push('change-mode');
                },
            },
            {
                id: 'uninstall',
                action: async () => {
                    mutations.push('uninstall');
                },
            },
        ],
        async (current) => {
            durable.push(structuredClone(current));
        }
    );
    assert.deepEqual(mutations, ['preflight', 'install']);
    assert.deepEqual(
        report.cases.map((item) => item.status),
        ['PASS', 'FAIL', 'SKIP', 'SKIP']
    );
    assert.match(report.cases[1].detail!, /transport lost/);
    assert.ok(report.completedAt);
    assert.equal(durable.length, 5);
    assert.deepEqual(
        (durable[1] as typeof report).cases.map((item) => item.status),
        ['PASS', 'FAIL']
    );
});

test('an unavailable fixture is SKIP and does not invoke its action', async () => {
    let invoked = false;
    const report = await executeCases(
        [
            {
                id: 'no-device',
                skip: 'No controlled availability fixture',
                action: async () => {
                    invoked = true;
                },
            },
            { id: 'read-only-followup', action: async () => 'checked' },
        ],
        async () => {}
    );
    assert.equal(invoked, false);
    assert.deepEqual(
        report.cases.map((item) => item.status),
        ['SKIP', 'PASS']
    );
    assert.equal(report.cases[1].detail, 'checked');
});

test('a failed guard blocks every subsequent UI mutation', async () => {
    let mutated = false;
    const report = await executeCases(
        [
            {
                id: 'target-guard',
                action: async () => {
                    throw new Error('serial mismatch');
                },
            },
            {
                id: 'install',
                action: async () => {
                    mutated = true;
                },
            },
        ],
        async () => {}
    );
    assert.equal(mutated, false);
    assert.deepEqual(
        report.cases.map((item) => item.status),
        ['FAIL', 'SKIP']
    );
});

test('transport gate rejects stale acknowledgements and requires exact owner receipt', async () => {
    const directory = await mkdtemp(resolve(process.cwd(), '.gui-owner-gate-'));
    const gate = resolve(directory, 'transport');
    try {
        await writeFile(
            gate + '.response.json',
            JSON.stringify({ nonce: 'stale', completed: true })
        );
        const pending = ownerTransportGate(gate, 'disconnect', 'emulator-5582', 2000);
        let request;
        while (!request) {
            request = await readFile(gate + '.request.json', 'utf8')
                .then(JSON.parse)
                .catch(() => null);
            if (!request) await new Promise((resolve) => setTimeout(resolve, 10));
        }
        await writeFile(
            gate + '.response.json',
            JSON.stringify({ ...request, completed: true, mechanism: 'adb-wrapper' })
        );
        await pending;
        await assert.rejects(ownerTransportGate(gate, 'reconnect', 'emulator-5582', 0), /timeout/);
    } finally {
        await rm(directory, { recursive: true, force: true });
    }
});

test('loopback aliases are restricted to odd SDK emulator ADB ports', () => {
    for (const serial of ['emulator-5582', '127.0.0.1:5555', '127.0.0.1:5583', '127.0.0.1:5683'])
        assert.equal(isEmulatorTarget(serial), true);
    for (const serial of [
        '1234567',
        'localhost:5583',
        '192.168.0.1:5583',
        '127.0.0.2:5583',
        '127.0.0.1:5554',
        '127.0.0.1:5685',
        '127.0.0.1:05583',
        '127.0.0.1:65536',
    ])
        assert.equal(isEmulatorTarget(serial), false);
});

test('management resume rejects absent, unhealthy or different installed candidates', () => {
    assert.doesNotThrow(() =>
        assertManagementResume({ route: 'management', health: 'healthy', contentRelation: 'same' })
    );
    for (const current of [
        { route: 'absent', health: 'healthy', contentRelation: 'same' },
        { route: 'management', health: 'unhealthy', contentRelation: 'same' },
        { route: 'management', health: 'healthy', contentRelation: 'different' },
    ])
        assert.throws(() => assertManagementResume(current), /healthy exact/);
});

test('management resume skips previous install stages with a receipt and retains all later mutations', async () => {
    const invoked: string[] = [];
    const ids = [
        'guard',
        'license',
        'install-through-gui',
        'mode-hidden',
        'restore-through-gui',
        'uninstall-through-gui',
    ];
    const stages = ids.map((id) => ({
        id,
        action: async () => {
            invoked.push(id);
        },
    }));
    const report = await executeCases(
        managementResumeStages(stages, '/project/prior/report.json'),
        async () => {}
    );
    assert.deepEqual(invoked, [
        'guard',
        'mode-hidden',
        'restore-through-gui',
        'uninstall-through-gui',
    ]);
    assert.deepEqual(
        report.cases.map((item) => item.status),
        ['PASS', 'SKIP', 'SKIP', 'PASS', 'PASS', 'PASS']
    );
    assert.match(report.cases[2].detail!, /prior\/report.json/);
});

test('capture convergence waits through moving layouts and rejects a perpetually changing view', async () => {
    let reads = 0;
    const settled = await stableObservation(async () => (++reads < 4 ? reads : 4), String, 200, 1);
    assert.equal(settled, 4);
    assert.equal(reads, 6);
    await assert.rejects(
        stableObservation(async () => ++reads, String, 12, 1),
        /did not stabilize/
    );
});

test('capture stability includes busy and enabled transitions without waiting for log content', () => {
    const snapshot = {
        nodes: [
            {
                role: 'button',
                name: 'Install',
                bounds: { x: 0 },
                enabled: true,
                busy: null as string | null,
            },
            { role: 'textbox', name: 'Log', value: 'first receipt' },
        ],
    };
    const before = captureFingerprint(snapshot);
    snapshot.nodes[1].value = 'next receipt';
    assert.equal(captureFingerprint(snapshot), before);
    snapshot.nodes[0].enabled = false;
    assert.notEqual(captureFingerprint(snapshot), before);
    const disabled = captureFingerprint(snapshot);
    snapshot.nodes[0].busy = 'true';
    assert.notEqual(captureFingerprint(snapshot), disabled);
});

test('live log changes in aggregate main text preserve stable leaf labels and control state', async () => {
    let reads = 0;
    const settled = await stableObservation(
        async () => ({
            nodes: [
                {
                    tag: 'main',
                    role: 'main',
                    name: `Installation progress and live log receipt ${++reads}`,
                    bounds: { x: 24, y: 0, width: 960, height: 600 },
                    enabled: true,
                    busy: 'true',
                },
                { tag: 'textarea', role: 'textbox', name: 'Log', value: `receipt ${reads}` },
                { tag: 'button', role: 'button', name: 'Back', enabled: false },
                { tag: 'p', role: 'p', name: 'Transferring installation files' },
            ],
        }),
        captureFingerprint,
        40,
        1
    );
    assert.equal(reads, 3);
    const fingerprint = captureFingerprint(settled);
    for (const mutate of [
        (snapshot: typeof settled) => {
            snapshot.nodes[0].bounds!.width += 1;
        },
        (snapshot: typeof settled) => {
            snapshot.nodes[0].busy = 'false';
        },
        (snapshot: typeof settled) => {
            snapshot.nodes[0].enabled = false;
        },
        (snapshot: typeof settled) => {
            snapshot.nodes[2].name = 'Next';
        },
        (snapshot: typeof settled) => {
            snapshot.nodes[3].name = 'Verifying installation';
        },
    ]) {
        const changed = structuredClone(settled);
        mutate(changed);
        assert.notEqual(captureFingerprint(changed), fingerprint);
    }
});

test('background captures and animation advancement cannot accept timing', () => {
    const visible = { settled: true, visibility: 'visible' };
    assert.equal(captureTimingStatus(false, visible), 'REVIEW_REQUIRED');
    assert.equal(captureTimingStatus(true, visible), 'NOT_ACCEPTED_ANIMATION_TIME_ADVANCED');
    assert.equal(
        captureTimingStatus(false, { settled: false, visibility: 'hidden' }),
        'NOT_ACCEPTED_BACKGROUND_TIMING'
    );
    assert.equal(
        captureTimingStatus(false, { settled: false, visibility: 'visible' }),
        'NOT_ACCEPTED_RENDER_TIMING_UNCONFIRMED'
    );
    assert.equal(captureTimingStatus(false, undefined), 'NOT_ACCEPTED_RENDER_TIMING_UNCONFIRMED');
});

test('installation completion capture requires accumulated visible milestone list items', () => {
    const names = new Set(['Prepare', 'Transfer', 'Verify']);
    assert.deepEqual(
        assertInstallMilestones(
            {
                nodes: [
                    { tag: 'li', name: 'Prepare' },
                    { tag: 'li', name: 'Verify' },
                ],
            },
            names
        ),
        ['Prepare', 'Verify']
    );
    for (const nodes of [
        [{ tag: 'li', name: 'Prepare' }],
        [
            { tag: 'li', name: 'Prepare' },
            { tag: 'li', name: 'Prepare' },
        ],
        [
            { tag: 'div', name: 'Prepare' },
            { tag: 'div', name: 'Verify' },
        ],
    ])
        assert.throws(() => assertInstallMilestones({ nodes }, names), /accumulated milestones/);
});

test('minimal GUI suite has exactly eleven unique cases and groups mutations once', async () => {
    const invoked: string[] = [];
    const ids = [
        'russian-language-and-connection',
        'transport-loss-and-reconnect-before-install',
        'install-through-gui',
        'mode-hidden',
        'mode-none',
        'mode-interface',
        'before-restore-observation-gate',
        'restore-cancel',
        'restore-through-gui',
        'uninstall-cancel',
        'external-observation-gate',
        'uninstall-through-gui',
    ];
    const suite = minimalGuiStages(
        ids.map((id) => ({
            id,
            action: async () => {
                invoked.push(id);
            },
        }))
    );
    assert.equal(suite.length, 11);
    assert.deepEqual(
        [...new Set(suite.map((stage) => stage.id))].sort(),
        Array.from({ length: 11 }, (_, i) => `G${String(i + 1).padStart(2, '0')}`)
    );
    const report = await executeCases(suite, async () => {});
    assert.deepEqual(invoked, ids);
    for (const id of ['G04', 'G07', 'G08', 'G10', 'G11'])
        assert.equal(report.cases.find((item) => item.id === id)?.status, 'SKIP');
});

test('a failure within grouped modes blocks remaining modes, restore and uninstall', async () => {
    const invoked: string[] = [];
    const ids = [
        'russian-language-and-connection',
        'transport-loss-and-reconnect-before-install',
        'install-through-gui',
        'mode-hidden',
        'mode-none',
        'mode-interface',
        'before-restore-observation-gate',
        'restore-cancel',
        'restore-through-gui',
        'uninstall-cancel',
        'external-observation-gate',
        'uninstall-through-gui',
    ];
    const suite = minimalGuiStages(
        ids.map((id) => ({
            id,
            action: async () => {
                invoked.push(id);
                if (id === 'mode-none') throw new Error('readback mismatch');
            },
        }))
    );
    const report = await executeCases(suite, async () => {});
    assert.equal(report.cases.find((item) => item.id === 'G03')?.status, 'FAIL');
    assert.equal(invoked.at(-1), 'mode-none');
    assert.ok(!invoked.includes('uninstall-through-gui'));
});

test('fixture-only GUI suite never installs, restores or uninstalls', async () => {
    const invoked: string[] = [];
    const suite = minimalGuiStages(
        [
            'russian-language-and-connection',
            'transport-loss-and-reconnect-before-install',
            'install-through-gui',
        ].map((id) => ({
            id,
            action: async () => {
                invoked.push(id);
            },
        })),
        true
    );
    await executeCases(suite, async () => {});
    assert.deepEqual(invoked, [
        'russian-language-and-connection',
        'transport-loss-and-reconnect-before-install',
    ]);
});
