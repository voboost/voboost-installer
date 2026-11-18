import { waitConditionScript } from './client.ts';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { JSDOM } from 'jsdom';
import { assertLogControls } from './scenario.ts';
import {
    projectPath,
    run,
    snapshotScript,
    settleScript,
    waitForGuiGuard,
    GuiGuardNotReady,
    advanceHiddenAnimationsScript,
} from './client.ts';

test('GUI runner remains loopback and refuses external artifact paths', async () => {
    await assert.rejects(run({ port: 0, actions: [] }), /explicit loopback/);
    await assert.rejects(projectPath('/etc/passwd'), /project workspace/);
    assert.ok(snapshotScript.includes('getBoundingClientRect'));
    assert.ok(snapshotScript.includes('textLines'));
    assert.ok(!snapshotScript.includes('acceptanceToken'));
});

test('W3C transport creates and closes one session around real DOM commands', async () => {
    const seen: string[] = [];
    const server = createServer((request, response) => {
        seen.push(`${request.method} ${request.url}`);
        let body = '';
        request.on('data', (chunk) => {
            body += chunk;
        });
        request.on('end', () => {
            if (body) JSON.parse(body);
            if (request.url?.endsWith('/timeouts')) assert.equal(JSON.parse(body).script, 120_000);
            let value: unknown = null;
            if (request.url === '/session') value = { sessionId: 'test-session', capabilities: {} };
            if (request.url?.endsWith('/execute/sync')) value = { schemaVersion: 1, nodes: [] };
            if (request.url?.endsWith('/element'))
                value = { 'element-6066-11e4-a52e-4f735466cecf': 'button-1' };
            response.setHeader('content-type', 'application/json');
            response.end(JSON.stringify({ value }));
        });
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    try {
        const address = server.address();
        assert.ok(address && typeof address !== 'string');
        const report = await run({
            port: address.port,
            actions: [{ op: 'tree' }, { op: 'click', selector: 'button' }],
        });
        assert.equal(report.results.length, 2);
        assert.deepEqual(seen, [
            'POST /session',
            'POST /session/test-session/timeouts',
            'POST /session/test-session/execute/sync',
            'POST /session/test-session/element',
            'POST /session/test-session/element/button-1/click',
            'DELETE /session/test-session',
        ]);
    } finally {
        await new Promise<void>((resolve, reject) =>
            server.close((error) => (error ? reject(error) : resolve()))
        );
    }
});

test('production defaults and capabilities do not activate WebDriver', async () => {
    const manifest = await readFile(new URL('../../src-tauri/Cargo.toml', import.meta.url), 'utf8');
    assert.match(
        manifest,
        /tauri-plugin-wdio-webdriver = \{ version = "=1\.5\.0", optional = true \}/
    );
    assert.match(manifest, /default = \["desktop", "custom-protocol"\]/);
    const capability = await readFile(
        new URL('../../src-tauri/capabilities/default.json', import.meta.url),
        'utf8'
    );
    assert.ok(!capability.includes('wdio'));
    const entry = await readFile(new URL('../../src-tauri/src/lib.rs', import.meta.url), 'utf8');
    assert.match(entry, /#\[cfg\(feature = "gui-test"\)\][\s\S]*?init_with_port/);
});

test('rendered snapshot links nearest included parents and captures plain descriptions', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM(
        '<title>Installer</title><body><main><h1>Ready</h1><section><label for="accept">Accept</label><input type="checkbox" id="accept"><div>Device connected</div><button aria-label="Install"><svg><text>Icon</text></svg><span>Install now</span></button></section></main></body>',
        { runScripts: 'outside-only' }
    );
    try {
        const window = dom.window;
        window.HTMLElement.prototype.getBoundingClientRect = () => ({
            x: 1,
            y: 1,
            width: 100,
            height: 40,
            top: 1,
            left: 1,
            right: 101,
            bottom: 41,
            toJSON() {},
        });
        window.Range.prototype.getClientRects = () =>
            [{ x: 1, y: 1, width: 90, height: 20 }] as unknown as DOMRectList;
        const snapshot = window.Function(snapshotScript)() as {
            root: number;
            nodes: {
                index: number;
                parent: number | null;
                children: number[];
                tag: string;
                name: string;
                text: string;
                textLines: number;
            }[];
        };
        assert.equal(snapshot.root, 0);
        const root = snapshot.nodes[0];
        assert.equal(root.parent, null);
        assert.equal(root.name, 'Installer');
        const button = snapshot.nodes.find((node) => node.name === 'Install');
        assert.ok(button);
        const main = snapshot.nodes.find((node) => node.tag === 'main');
        assert.ok(main);
        assert.equal(main.parent, root.index);
        assert.equal(button.parent, main.index);
        const label = snapshot.nodes.find((node) => node.text === 'Install now');
        assert.ok(label);
        assert.equal(label.parent, button.index);
        assert.ok(button.children.includes(label.index));
        assert.ok(snapshot.nodes.some((node) => node.text === 'Device connected'));
        assert.ok(!snapshot.nodes.some((node) => node.text === 'Icon'));
        assert.equal(button.textLines, 1);
        assert.equal(snapshot.nodes.find((node) => node.tag === 'input')?.name, 'Accept');
    } finally {
        dom.window.close();
    }
});

test('render barrier returns bounded fallback when animation frames never arrive', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM('<body>Visible page</body>', {
        runScripts: 'outside-only',
        pretendToBeVisual: true,
    });
    try {
        dom.window.document.getAnimations = () => [];
        dom.window.requestAnimationFrame = () => 1;
        const start = Date.now();
        const result = await new Promise<any>((resolve, reject) => {
            const watchdog = setTimeout(() => reject(new Error('render fallback hung')), 1500);
            dom.window.Function(settleScript)((value: any) => {
                clearTimeout(watchdog);
                resolve(value);
            });
        });
        assert.equal(result.settled, false);
        assert.equal(result.reason, 'frame-not-confirmed');
        assert.ok(Date.now() - start < 1500);
    } finally {
        dom.window.close();
    }
});

test('guard readiness retries only missing bootstrap and never accepts mismatched identity', async () => {
    let attempts = 0;
    await waitForGuiGuard(async () => {
        if (++attempts < 2) throw new GuiGuardNotReady('loading');
    }, 1000);
    assert.equal(attempts, 2);
    await assert.rejects(
        waitForGuiGuard(async () => {
            throw new Error('guard mismatch');
        }, 1000),
        /guard mismatch/
    );
    await assert.rejects(
        waitForGuiGuard(async () => {
            throw new GuiGuardNotReady('loading');
        }, 0),
        /did not become ready/
    );
});

test('real W3C guard lookup waits through an empty document but rejects a wrong native descriptor', async () => {
    let reads = 0;
    let wrong = false;
    const server = createServer((request, response) => {
        let value: unknown = null;
        if (request.url === '/session') value = { sessionId: 'guard-session', capabilities: {} };
        if (request.url?.endsWith('/execute/sync') && ++reads > 1) {
            const address = server.address();
            assert.ok(address && typeof address !== 'string');
            value = {
                schemaVersion: 1,
                serial: wrong ? 'emulator-5584' : 'emulator-5582',
                webdriverPort: address.port,
            };
        }
        response.setHeader('content-type', 'application/json');
        response.end(JSON.stringify({ value }));
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    try {
        const address = server.address();
        assert.ok(address && typeof address !== 'string');
        const probe = () =>
            run({ port: address.port, actions: [{ op: 'guard', serial: 'emulator-5582' }] });
        await waitForGuiGuard(probe, 2000);
        assert.equal(reads, 2);
        wrong = true;
        await assert.rejects(waitForGuiGuard(probe, 2000), /does not match/);
        assert.equal(reads, 4);
    } finally {
        await new Promise<void>((resolve, reject) =>
            server.close((error) => (error ? reject(error) : resolve()))
        );
    }
});

test('hidden animation fixture validates guard, finishes finite effects only and preserves visible animations', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM('<body><button id="target">Restore</button></body>', {
        runScripts: 'outside-only',
    });
    const window = dom.window;
    try {
        Object.defineProperty(window, '__VOBOOST_GUI_TEST__', {
            value: Object.freeze({
                schemaVersion: 1,
                serial: 'emulator-5582',
                webdriverPort: 4388,
            }),
        });
        let hidden = true;
        Object.defineProperty(window.document, 'hidden', { get: () => hidden });
        Object.defineProperty(window.document, 'visibilityState', {
            get: () => (hidden ? 'hidden' : 'visible'),
        });
        let finished = 0;
        const animation = (endTime: number, iterations: number) => ({
            effect: {
                target: window.document.querySelector('button'),
                getComputedTiming: () => ({ endTime, iterations }),
            },
            playState: 'running',
            currentTime: 0,
            startTime: null,
            finish() {
                finished++;
                this.playState = 'finished';
                this.currentTime = endTime;
            },
        });
        window.document.getAnimations = () =>
            [animation(250, 1), animation(Infinity, Infinity)] as any;
        const invoke = (serial = 'emulator-5582') =>
            window.Function(advanceHiddenAnimationsScript)(serial, 4388);
        const receipt = invoke();
        assert.equal(finished, 1);
        assert.equal(receipt.targets.length, 1);
        assert.equal(receipt.animationAcceptance, false);
        assert.equal(receipt.timeAdvanced, true);
        hidden = false;
        assert.equal(invoke().timeAdvanced, false);
        assert.equal(finished, 1);
        assert.throws(() => invoke('emulator-5584'), /guard mismatch/);
        assert.equal(finished, 1);
    } finally {
        dom.window.close();
    }
});

test('hidden finite finished animation receives one synthetic finish event for the stalled native event gap', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM('<body><div id="dialog"></div></body>', { runScripts: 'outside-only' });
    const w = dom.window;
    try {
        Object.defineProperty(w, '__VOBOOST_GUI_TEST__', {
            value: Object.freeze({
                schemaVersion: 1,
                serial: 'emulator-5582',
                webdriverPort: 4388,
            }),
        });
        Object.defineProperty(w.document, 'hidden', { value: true });
        let delivered = 0;
        const animation = new w.EventTarget() as any;
        animation.effect = {
            target: w.document.querySelector('div'),
            getComputedTiming: () => ({ endTime: 250, iterations: 1 }),
        };
        animation.playState = 'finished';
        animation.currentTime = 250;
        animation.startTime = null;
        animation.onfinish = () => {
            delivered++;
        };
        animation.addEventListener('finish', animation.onfinish);
        animation.finish = () => {
            throw new Error('Already finished animation must not be restarted');
        };
        w.document.getAnimations = () => [animation];
        const run = () => w.Function(advanceHiddenAnimationsScript)('emulator-5582', 4388);
        const first = run();
        assert.equal(first.targets[0].syntheticFinishDelivered, true);
        assert.equal(first.animationAcceptance, false);
        assert.equal(first.timeAdvanced, false);
        assert.equal(delivered, 1);
        assert.equal(run().targets.length, 0);
        assert.equal(delivered, 1);
    } finally {
        w.close();
    }
});

test('wait fails fast only for the current explicit visible operation error', async () => {
    const { JSDOM } = await import('jsdom');
    const dom = new JSDOM(
        '<body><main class="management-screen"><div>Warning</div><textarea>old error</textarea></main><div data-operation-result="success">Saved</div></body>',
        { runScripts: 'outside-only' }
    );
    const w = dom.window;
    try {
        w.HTMLElement.prototype.getBoundingClientRect = () => ({ width: 100, height: 40 }) as any;
        const evaluate = () =>
            w.Function(waitConditionScript)(
                '.welcome-screen__root',
                'visible',
                '',
                '[data-operation-result="error"]'
            );
        assert.equal(evaluate(), false);
        const error = w.document.createElement('div');
        error.dataset.operationResult = 'error';
        error.textContent = 'Watchdog rejected';
        w.document.body.append(error);
        assert.equal(evaluate().failure, 'Watchdog rejected');
        error.style.display = 'none';
        assert.equal(evaluate(), false);
        error.style.display = '';
        error.remove();
        assert.equal(evaluate(), false);
    } finally {
        w.close();
    }
});

test('management portals operation toasts and keeps inspection diagnostics in the page', async () => {
    const source = await readFile(
        new URL('../../src/screens/ManagementScreen/ManagementScreen.tsx', import.meta.url),
        'utf8'
    );
    assert.match(source, /<Toast data-operation-result=\{intent\}>/);
    assert.match(source, /useToastController\(toasterId\)/);
    assert.match(source, /<Toaster toasterId=\{toasterId\} position="top-end" \/>/);
    assert.doesNotMatch(source, /<MessageBar intent="warning"[^>]*data-operation-result/);
});

test('Log and Copy remain adjacent with a 40px copy icon in either toggle state', () => {
    for (const pressed of ['false', 'true']) {
        const log = {
            role: 'button',
            name: 'Log',
            pressed,
            bounds: { x: 100, y: 20, width: 64, height: 40 },
        };
        const copy = {
            role: 'button',
            name: 'Copy Log',
            bounds: { x: 168, y: 20, width: 40, height: 40 },
        };
        assertLogControls({ nodes: [log, copy] });
        assert.throws(() => assertLogControls({ nodes: [log] }), /one Copy Log/);
        assert.throws(
            () =>
                assertLogControls({
                    nodes: [log, { ...copy, bounds: { ...copy.bounds, width: 96 } }],
                }),
            /40px/
        );
        assert.throws(
            () =>
                assertLogControls({
                    nodes: [log, { ...copy, bounds: { ...copy.bounds, x: 180 } }],
                }),
            /immediately beside/
        );
    }
});

test('snapshot includes overflowing main surfaces instead of silently omitting them', () => {
    const window = new JSDOM('<body><main><button>Continue</button></main></body>', {
        runScripts: 'outside-only',
    }).window;
    try {
        window.Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
        const main = window.document.querySelector('main')!;
        Object.defineProperties(main, {
            clientHeight: { value: 100 },
            scrollHeight: { value: 111 },
        });
        main.getBoundingClientRect = () => ({ x: 0, y: 0, width: 500, height: 100 }) as DOMRect;
        const snapshot = window.eval(snapshotScript.replace(/^return /, ''));
        const node = snapshot.nodes.find((item: any) => item.tag === 'main');
        assert.ok(node, 'Main layout must be observable');
        assert.equal(node.overflow, true);
    } finally {
        window.close();
    }
});

test('delayed native guard survives a busy background WebView beyond five seconds', async () => {
    let delayed = false;
    const server = createServer((request, response) => {
        let value: unknown = null;
        if (request.url === '/session') value = { sessionId: 'delayed-guard', capabilities: {} };
        let delay = 0;
        if (request.url?.endsWith('/execute/sync')) {
            const address = server.address();
            assert.ok(address && typeof address !== 'string');
            value = { schemaVersion: 1, serial: 'emulator-5582', webdriverPort: address.port };
            if (!delayed) {
                delayed = true;
                delay = 6200;
            }
        }
        const reply = () => {
            response.setHeader('content-type', 'application/json');
            response.end(JSON.stringify({ value }));
        };
        if (delay) setTimeout(reply, delay);
        else reply();
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    try {
        const address = server.address();
        assert.ok(address && typeof address !== 'string');
        const result = await run({
            port: address.port,
            actions: [{ op: 'guard', serial: 'emulator-5582' }],
        });
        assert.equal((result.results[0].value as any).serial, 'emulator-5582');
    } finally {
        await new Promise<void>((resolve, reject) =>
            server.close((error) => (error ? reject(error) : resolve()))
        );
    }
});
