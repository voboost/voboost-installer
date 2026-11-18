import { writeFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { projectPath } from './client.ts';

// Reads the real document; no screenshot rasterization or focus changes.
export const dialogDiagnosticsScript = `return (() => {
    const describe = element => {
        const style = getComputedStyle(element);
        const box = element.getBoundingClientRect();
        return {
            tag: element.tagName, id: element.id, role: element.getAttribute('role'),
            className: typeof element.className === 'string' ? element.className : '',
            text: (element.textContent || '').trim().slice(0, 500),
            bounds: {x:box.x,y:box.y,width:box.width,height:box.height},
            style: Object.fromEntries(['display','visibility','opacity','transform','position','zIndex','contentVisibility','animationName','animationPlayState','transitionProperty'].map(key => [key,style[key]])),
        };
    };
    const dialogs = [...document.querySelectorAll('[role="dialog"],[role="alertdialog"]')].map(element => {
        const ancestors = [];
        for (let parent=element.parentElement; parent; parent=parent.parentElement) ancestors.push(describe(parent));
        const box=element.getBoundingClientRect();
        const x=Math.max(0,Math.min(innerWidth-1,box.x+box.width/2));
        const y=Math.max(0,Math.min(innerHeight-1,box.y+box.height/2));
        return {element:describe(element),ancestors,centerStack:document.elementsFromPoint(x,y).slice(0,12).map(describe)};
    });
    return {
        capturedAt:new Date().toISOString(), visibility:document.visibilityState, hidden:document.hidden,
        focused:document.hasFocus(), window:{width:innerWidth,height:innerHeight,screenX,screenY,scale:devicePixelRatio},
        dialogs,
        animations:document.getAnimations().map(animation => {
            const timing=animation.effect?.getComputedTiming();
            const target=animation.effect?.target;
            return {playState:animation.playState,currentTime:animation.currentTime,startTime:animation.startTime,
                pending:animation.pending,finite:Number.isFinite(timing?.endTime),
                endTime:Number.isFinite(timing?.endTime)?timing.endTime:String(timing?.endTime),progress:timing?.progress,
                target:target instanceof Element?describe(target):null};
        }),
    };
})();`;

// Bounded read-only wait. Infinite progress spinners are deliberately excluded.
// A hidden window is reported explicitly; timeout does not claim a painted frame.
export const waitForFiniteAnimationsScript = `const done=arguments[arguments.length-1];
const limit=Math.min(3000,Math.max(0,Number(arguments[0])||1500));
const started=Date.now(); let finished=false; let timer;
const candidates=document.getAnimations().filter(a=>a.playState!=='finished' && a.playState!=='idle' && Number.isFinite(a.effect?.getComputedTiming().endTime));
const finish=reason=>{if(finished)return;finished=true;clearTimeout(timer);done({reason,elapsedMs:Date.now()-started,visibility:document.visibilityState,waited:candidates.length,remaining:candidates.filter(a=>a.playState!=='finished' && a.playState!=='idle').length,paintConfirmed:false});};
timer=setTimeout(()=>finish('finite-animation-timeout'),limit);
Promise.all(candidates.map(a=>a.finished.catch(()=>null))).then(()=>finish('finite-animations-complete'));`;

export async function diagnose(port: number, session: string, destination: string) {
    if (!Number.isInteger(port) || port < 1 || port > 65535 || !/^[a-zA-Z0-9-]+$/.test(session)) {
        throw new Error('Expected explicit loopback port and existing WebDriver session ID');
    }
    const target = await projectPath(destination);
    const call = async (endpoint: string, body: unknown) => {
        const response = await fetch(`http://127.0.0.1:${port}/session/${session}${endpoint}`, {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify(body),
            signal: AbortSignal.timeout(10_000),
        });
        const result = (await response.json()) as { value: any };
        if (!response.ok || result.value?.error) throw new Error(JSON.stringify(result.value));
        return result.value;
    };
    const before = await call('/execute/sync', { script: dialogDiagnosticsScript, args: [] });
    const wait = await call('/execute/async', {
        script: waitForFiniteAnimationsScript,
        args: [1500],
    });
    const after = await call('/execute/sync', { script: dialogDiagnosticsScript, args: [] });
    const report = { schemaVersion: 1, port, session, before, wait, after };
    await writeFile(target, JSON.stringify(report, null, 2) + '\n');
    return report;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const [, , port, session, output] = process.argv;
    if (!output)
        throw new Error(
            'Usage: node dialog-diagnostics.ts PORT EXISTING_SESSION PROJECT_REPORT.json'
        );
    console.log(JSON.stringify(await diagnose(Number(port), session, output), null, 2));
}
