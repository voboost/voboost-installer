import { mkdir, open, readFile, realpath, unlink, writeFile } from 'node:fs/promises';
import { dirname, isAbsolute, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const workspace = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const elementKey = 'element-6066-11e4-a52e-4f735466cecf';
export class GuiGuardNotReady extends Error {}

export async function waitForGuiGuard(
    probe: () => Promise<unknown>,
    timeoutMs = 120_000
): Promise<void> {
    const deadline = Date.now() + timeoutMs;
    while (true) {
        try {
            await probe();
            return;
        } catch (error) {
            if (!(error instanceof GuiGuardNotReady)) throw error;
            if (Date.now() >= deadline)
                throw new Error('Native GUI test guard did not become ready');
            await new Promise((resolve) => setTimeout(resolve, 100));
        }
    }
}

export function isEmulatorTarget(serial: string): boolean {
    if (/^emulator-[1-9][0-9]*$/.test(serial)) return true;
    const match = /^127\.0\.0\.1:([1-9][0-9]*)$/.exec(serial);
    if (!match) return false;
    const port = Number(match[1]);
    return port >= 5555 && port <= 5683 && port % 2 === 1;
}

export const snapshotScript = `return (() => {
    const nodes = [];
    const included = new Map();
    const semantic = 'body,main,button,input,select,textarea,a,[role],[aria-busy],h1,h2,h3,p,label,li,legend,summary,[data-testid]';
    const elements = [...document.querySelectorAll('body,body *')].filter(element =>
        !element.closest('svg,script,style,noscript') &&
        (element.matches(semantic) || [...element.childNodes].some(node => node.nodeType === Node.TEXT_NODE && node.textContent.trim()))
    ).slice(0, 5000);
    for (const element of elements) {
        const box = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        const visible = box.width > 0 && box.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
        if (!visible) continue;
        const range = document.createRange();
        const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
        const linePositions = [];
        while (walker.nextNode()) {
            if (!walker.currentNode.textContent.trim()) continue;
            range.selectNodeContents(walker.currentNode);
            for (const rect of range.getClientRects()) if (rect.width > 0 && rect.height > 0) linePositions.push(Math.round(rect.y));
        }
        const role = element.getAttribute('role') || ({ BUTTON:'button', INPUT:element.type === 'checkbox' ? 'checkbox' : 'textbox', TEXTAREA:'textbox', SELECT:'combobox', A:'link' })[element.tagName] || element.tagName.toLowerCase();
        const labels = (element.getAttribute('aria-labelledby') || '').split(/\\s+/).map(id => document.getElementById(id)?.textContent || '').join(' ').trim();
        const nativeLabels = [...(element.labels || [])].map(label => label.innerText || label.textContent || '').join(' ').trim();
        const name = element.getAttribute('aria-label') || labels || nativeLabels || element.innerText || element.textContent || '';
        const index = nodes.length;
        let ancestor = element.parentElement;
        while (ancestor && !included.has(ancestor)) ancestor = ancestor.parentElement;
        const parent = ancestor ? included.get(ancestor) : null;
        included.set(element, index);
        if (parent !== null) nodes[parent].children.push(index);
        const text = [...element.childNodes].filter(node => node.nodeType === Node.TEXT_NODE).map(node => node.textContent.trim()).filter(Boolean).join(' ');
        nodes.push({ index, parent, children:[], text, value:element.tagName==='TEXTAREA'?element.value.slice(-65536):undefined, valueLength:element.tagName==='TEXTAREA'?element.value.length:undefined, busy:element.getAttribute('aria-busy'), id:element.getAttribute('data-testid') || element.id || null, tag:element.tagName.toLowerCase(), role, name:element === document.body ? document.title : name.trim(), enabled:!element.disabled && element.getAttribute('aria-disabled') !== 'true', visible, pressed:element.getAttribute('aria-pressed'), checked:element.checked ?? element.getAttribute('aria-checked'), bounds:{x:box.x,y:box.y,width:box.width,height:box.height}, textLines:new Set(linePositions).size, overflow:element.scrollWidth > element.clientWidth + 1 || element.scrollHeight > element.clientHeight + 1 });
    }
    return { schemaVersion:1, capturedAt:new Date().toISOString(), title:document.title, language:document.documentElement.lang, window:{width:innerWidth,height:innerHeight,scale:devicePixelRatio}, root:nodes.length ? 0 : null, truncated:elements.length === 5000, nodes };
})();`;

export const waitConditionScript = `const failed=arguments[3]&&document.querySelector(arguments[3]); if(failed){const b=failed.getBoundingClientRect();const s=getComputedStyle(failed);if(b.width>0&&b.height>0&&s.display!=='none'&&s.visibility!=='hidden')return {failure:failed.textContent.trim()};} const e=document.querySelector(arguments[0]); const p=arguments[1]; if(p==='absent')return !e; if(!e)return false; const r=e.getBoundingClientRect(); if(p==='enabled')return !e.disabled&&e.getAttribute('aria-disabled')!=='true';if(p==='text')return e.textContent.includes(arguments[2]);return r.width>0&&r.height>0&&getComputedStyle(e).visibility!=='hidden';`;

export const advanceHiddenAnimationsScript = `const d=Object.getOwnPropertyDescriptor(window,'__VOBOOST_GUI_TEST__'); const g=d?.value; if(!d||d.writable||d.configurable||!g||!Object.isFrozen(g)||g.schemaVersion!==1||g.serial!==arguments[0]||g.webdriverPort!==arguments[1]) throw new Error('Native GUI test guard mismatch before animation advance'); const result={visibility:document.visibilityState,animationAcceptance:false,timeAdvanced:false,targets:[]}; if(!document.hidden)return result; const key=Symbol.for('voboost.gui-test.finished-events'); if(!window[key])Object.defineProperty(window,key,{value:new WeakSet()}); const delivered=window[key]; for(const a of document.getAnimations()){const t=a.effect?.getComputedTiming(); if(!t||!Number.isFinite(t.endTime)||!Number.isFinite(t.iterations)||a.playState==='idle')continue; if(a.playState==='finished'&&(typeof a.onfinish!=='function'||delivered.has(a)))continue; const e=a.effect?.target; const item={tag:e?.tagName,id:e?.id,classes:typeof e?.className==='string'?e.className:null,before:{currentTime:a.currentTime,startTime:a.startTime,playState:a.playState},endTime:t.endTime}; try{if(a.playState!=='finished'){a.finish();result.timeAdvanced=true;} if(a.playState==='finished'&&typeof a.onfinish==='function'&&!delivered.has(a)){delivered.add(a);a.dispatchEvent(new Event('finish'));item.syntheticFinishDelivered=true;}else{item.syntheticFinishDelivered=false;} item.after={currentTime:a.currentTime,startTime:a.startTime,playState:a.playState};}catch(error){item.error=String(error);} result.targets.push(item);} return result;`;

export const settleScript = `const done=arguments[arguments.length-1]; const started=Date.now(); const active=document.getAnimations().filter(a=>a.playState==='running' && Number.isFinite(a.effect?.getComputedTiming().endTime)).length; const fallback=new Promise(resolve=>setTimeout(()=>resolve({settled:false,reason:'frame-not-confirmed',visibility:document.visibilityState,activeAnimations:active,elapsedMs:Date.now()-started}),350)); const frame=new Promise(resolve=>{if(document.visibilityState!=='visible')return;requestAnimationFrame(()=>requestAnimationFrame(()=>resolve({settled:true,reason:'two-animation-frames',visibility:document.visibilityState,activeAnimations:active,elapsedMs:Date.now()-started})));}); Promise.race([frame,fallback]).then(done);`;

export async function projectPath(value: string): Promise<string> {
    const target = resolve(workspace, value);
    const base = await realpath(workspace);
    const parent = await realpath(dirname(target));
    if (relative(base, parent).startsWith('..') || isAbsolute(relative(base, parent))) {
        throw new Error('GUI artifacts and requests must remain inside the project workspace');
    }
    const actual = await realpath(target).catch(() => target);
    if (relative(base, actual).startsWith('..') || isAbsolute(relative(base, actual))) {
        throw new Error('GUI path escapes the project workspace');
    }
    return target;
}

type Action = {
    op: 'tree' | 'screenshot' | 'click' | 'value' | 'wait' | 'guard' | 'settle';
    serial?: string;
    selector?: string;
    target?: { role: string; name: string };
    text?: string;
    path?: string;
    timeoutMs?: number;
    failureSelector?: string;
    predicate?: 'visible' | 'absent' | 'enabled' | 'text';
};
type Request = {
    port: number;
    actions: Action[];
    advanceHiddenAnimations?: boolean;
    serial?: string;
};

export async function run(request: Request) {
    if (!Number.isInteger(request.port) || request.port < 1 || request.port > 65535) {
        throw new Error('An explicit loopback WebDriver port is required');
    }
    const lockDirectory = resolve(workspace, '.work162');
    await mkdir(lockDirectory, { recursive: true });
    const lockPath = await projectPath(
        resolve(lockDirectory, `gui-webdriver-${request.port}.lock`)
    );
    const owner = await open(lockPath, 'wx').catch(() => {
        throw new Error(`GUI port ${request.port} already has a client owner; inspect ${lockPath}`);
    });
    await owner.writeFile(String(process.pid));
    try {
        const base = `http://127.0.0.1:${request.port}`;
        const call = async (method: string, path: string, body?: unknown, timeoutMs = 120_000) => {
            const started = Date.now();
            if (process.env.VOBOOST_GUI_TRACE === '1') console.error(`GUI ${method} ${path}`);
            const response = await fetch(base + path, {
                method,
                headers: { 'content-type': 'application/json' },
                body: body === undefined ? undefined : JSON.stringify(body),
                signal: AbortSignal.timeout(timeoutMs),
            }).catch((error) => {
                throw new Error(
                    `WebDriver ${method} ${path} after ${Date.now() - started}ms: ${String(error)}`
                );
            });
            const json = (await response.json()) as { value: any };
            if (!response.ok || json.value?.error) {
                throw new Error(JSON.stringify(json.value));
            }
            return json.value;
        };
        const session = await call('POST', '/session', { capabilities: { alwaysMatch: {} } });
        const prefix = `/session/${session.sessionId}`;
        const results = [];
        try {
            // Each action batch opens a fresh W3C session; configure its script
            // budget before sync commands as well as asynchronous render barriers.
            await call('POST', prefix + '/timeouts', { script: 120_000 });
            const animationAdvances: unknown[] = [];
            const advance = async () => {
                if (!request.advanceHiddenAnimations) return;
                if (!request.serial || !isEmulatorTarget(request.serial))
                    throw new Error('Animation fixture requires an exact emulator target');
                animationAdvances.push(
                    await call('POST', prefix + '/execute/sync', {
                        script: advanceHiddenAnimationsScript,
                        args: [request.serial, request.port],
                    })
                );
            };
            for (const action of request.actions) {
                if (action.op !== 'guard') await advance();
                if (!action.selector && action.target) {
                    const id = `gui-target-${Date.now()}-${Math.random().toString(16).slice(2)}`;
                    await call('POST', prefix + '/execute/sync', {
                        script: `const [role,name,id]=arguments; const elements=[...document.querySelectorAll('button,input,a,select,[role]')]; const matches=elements.filter(e=>{ const r=e.getAttribute('role')||(e.tagName==='BUTTON'?'button':e.tagName==='A'?'link':e.type==='checkbox'?'checkbox':e.tagName==='SELECT'?'combobox':'textbox'); const labelled=(e.getAttribute('aria-labelledby')||'').split(/\\s+/).map(i=>document.getElementById(i)?.textContent||'').join(' ').trim(); const nativeLabels=[...(e.labels||[])].map(l=>l.innerText||l.textContent||'').join(' ').trim(); const n=(e.getAttribute('aria-label')||labelled||nativeLabels||e.innerText||e.textContent||'').trim(); const b=e.getBoundingClientRect(); return r===role && n===name && b.width>0 && b.height>0; }); if(matches.length!==1) throw new Error('Expected one accessible target, found '+matches.length); matches[0].setAttribute('data-gui-target',id); return true;`,
                        args: [action.target.role, action.target.name, id],
                    });
                    action.selector = `[data-gui-target="${id}"]`;
                }
                const startedAt = Date.now();
                let value: unknown;
                if (action.op === 'guard') {
                    value = await call(
                        'POST',
                        prefix + '/execute/sync',
                        {
                            script: `const descriptor=Object.getOwnPropertyDescriptor(window,'__VOBOOST_GUI_TEST__'); if (!descriptor) return null; return !descriptor.writable && !descriptor.configurable && descriptor.value && Object.isFrozen(descriptor.value) ? descriptor.value : {invalidDescriptor:true};`,
                            args: [],
                        },
                        120_000
                    );
                    const guard = value as {
                        schemaVersion?: number;
                        serial?: string;
                        webdriverPort?: number;
                    } | null;
                    if (guard === null)
                        throw new GuiGuardNotReady(
                            'Native GUI bootstrap has not installed its test guard'
                        );
                    if (
                        !guard ||
                        guard.schemaVersion !== 1 ||
                        typeof guard.serial !== 'string' ||
                        guard.serial !== action.serial ||
                        guard.webdriverPort !== request.port ||
                        !isEmulatorTarget(guard.serial)
                    ) {
                        throw new Error(
                            'Native GUI test guard does not match the requested emulator and port'
                        );
                    }
                } else if (action.op === 'settle') {
                    value = await call(
                        'POST',
                        prefix + '/execute/async',
                        {
                            script: settleScript,
                            args: [],
                        },
                        120_000
                    );
                } else if (action.op === 'tree') {
                    value = await call('POST', prefix + '/execute/sync', {
                        script: snapshotScript,
                        args: [],
                    });
                    if (action.path)
                        await writeFile(
                            await projectPath(action.path),
                            JSON.stringify(value, null, 2) + '\n'
                        );
                } else if (action.op === 'screenshot') {
                    if (!action.path?.endsWith('.png'))
                        throw new Error('Screenshot requires a project .png path');
                    let endpoint = prefix + '/screenshot';
                    if (action.selector) {
                        const element = await call('POST', prefix + '/element', {
                            using: 'css selector',
                            value: action.selector,
                        });
                        endpoint = `${prefix}/element/${element[elementKey]}/screenshot`;
                    }
                    const png = await call('GET', endpoint);
                    const destination = await projectPath(action.path);
                    await writeFile(destination, Buffer.from(png, 'base64'));
                    value = { path: destination };
                } else if (action.op === 'click' || action.op === 'value') {
                    if (!action.selector) throw new Error('Action requires a CSS selector');
                    const element = await call('POST', prefix + '/element', {
                        using: 'css selector',
                        value: action.selector,
                    });
                    const path = `${prefix}/element/${element[elementKey]}`;
                    value =
                        action.op === 'click'
                            ? await call('POST', path + '/click', {})
                            : await call('POST', path + '/value', { text: action.text ?? '' });
                    await advance();
                } else if (action.op === 'wait') {
                    if (!action.selector) throw new Error('Wait requires a CSS selector');
                    const deadline = Date.now() + (action.timeoutMs ?? 120_000);
                    do {
                        await advance();
                        value = await call('POST', prefix + '/execute/sync', {
                            script: waitConditionScript,
                            args: [
                                action.selector,
                                action.predicate ?? 'visible',
                                action.text ?? '',
                                action.failureSelector ?? '',
                            ],
                        });
                        if (value && typeof value === 'object' && 'failure' in value)
                            throw new Error(`Visible operation failure: ${value.failure}`);
                        if (value) break;
                        if (Date.now() >= deadline)
                            throw new Error(`Wait timed out: ${JSON.stringify(action)}`);
                        await new Promise((resolve) => setTimeout(resolve, 100));
                    } while (true);
                } else {
                    throw new Error('Unsupported GUI action');
                }
                results.push({ op: action.op, elapsedMs: Date.now() - startedAt, value });
            }
            return { schemaVersion: 1, results, animationAdvances };
        } catch (error) {
            if (error instanceof GuiGuardNotReady) throw error;
            const tree = await call(
                'POST',
                prefix + '/execute/sync',
                {
                    script: snapshotScript,
                    args: [],
                },
                5000
            ).catch(() => null);
            throw new Error(JSON.stringify({ message: String(error), completed: results, tree }));
        } finally {
            await call('DELETE', prefix, undefined, 5000).catch(() => {});
        }
    } finally {
        await owner.close();
        await unlink(lockPath);
    }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    const requestFile = process.argv[2];
    if (!requestFile) throw new Error('Usage: node tools/gui/client.ts PROJECT_REQUEST.json');
    const request = JSON.parse(await readFile(await projectPath(requestFile), 'utf8')) as Request;
    console.log(JSON.stringify(await run(request), null, 2));
}
