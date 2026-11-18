import { mkdirSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const output = fileURLToPath(new URL('../../src/assets/images/', import.meta.url));
const palette = `:root{--body:#34475b;--edge:#25374a;--metal:#dce5ed;--metal-edge:#71879a;--socket:#142635;--tongue:#7198b3;--cord:#526b80;--highlight:#eef5fa;--accent:#0878c9;--halo:#e8f3fc;--panel:#edf2f7;--line:#c4d1dd}@media(prefers-color-scheme:dark){:root{--body:#8b9fb1;--edge:#c6d4df;--metal:#c7d6e2;--metal-edge:#8ca6ba;--socket:#172b3c;--tongue:#83b5d8;--cord:#8aa7bd;--highlight:#e5f3ff;--accent:#6fc4ff;--halo:#1e3449;--panel:#273c50;--line:#50697e}}`;
const defs = `<style>${palette}.body{fill:url(#body-material);stroke:var(--edge);stroke-width:2}.metal{fill:url(#metal-material);stroke:var(--metal-edge);stroke-width:2}.socket{fill:var(--socket)}.cord{fill:none;stroke:var(--cord);stroke-width:12;stroke-linecap:round;stroke-linejoin:round}.rib{fill:none;stroke:var(--highlight);stroke-opacity:.25;stroke-width:3}.accent{fill:none;stroke:var(--accent);stroke-width:3;stroke-linecap:round;stroke-linejoin:round}</style>
<defs>
<linearGradient id="body-material" x1="0" y1="0" x2=".85" y2="1"><stop stop-color="var(--body)"/><stop offset=".18" stop-color="var(--edge)"/><stop offset=".5" stop-color="var(--body)"/><stop offset="1" stop-color="var(--edge)"/></linearGradient>
<linearGradient id="metal-material" x1="0" y1="0" x2="1" y2=".8"><stop stop-color="var(--highlight)"/><stop offset=".32" stop-color="var(--metal)"/><stop offset=".55" stop-color="var(--highlight)"/><stop offset="1" stop-color="var(--metal-edge)"/></linearGradient>
<symbol id="usb-a" viewBox="-55 -95 110 195"><path class="cord" d="M0-95V-44"/><rect class="body" x="-42" y="-48" width="84" height="84" rx="14"/><path class="rib" d="M-28-29H28M-28-19H28M-28-9H28"/><rect class="metal" x="-32" y="36" width="64" height="62" rx="3"/><path class="socket" d="M-21 51H-7V64H-21ZM7 51H21V64H7Z"/><path fill="none" stroke="var(--metal-edge)" stroke-width="2" d="M-29 86H29"/></symbol>
<symbol id="usb-c" viewBox="-55 -95 110 195"><path class="cord" d="M0-95V-30"/><rect class="body" x="-31" y="-34" width="62" height="84" rx="20"/><path class="rib" d="M-18-12H18M-18-2H18"/><rect class="metal" x="-23" y="50" width="46" height="43" rx="15"/><path fill="none" stroke="var(--metal-edge)" stroke-width="3" d="M-13 80H13"/></symbol>
<symbol id="adapter" viewBox="-65 -95 130 195"><rect class="metal" x="-22" y="-89" width="44" height="46" rx="14"/><rect class="body" x="-55" y="-45" width="110" height="133" rx="22"/><rect class="metal" x="-43" y="39" width="86" height="36" rx="5"/><rect class="socket" x="-35" y="46" width="70" height="22" rx="2"/><path stroke="var(--tongue)" stroke-width="7" d="M-29 61H29"/><path class="rib" d="M-36-24H36"/></symbol>
<symbol id="port-c" viewBox="0 0 90 50"><rect class="metal" x="2" y="6" width="86" height="38" rx="19"/><rect class="socket" x="10" y="14" width="70" height="22" rx="11"/><path stroke="var(--tongue)" stroke-width="5" stroke-linecap="round" d="M24 25H66"/></symbol>
<symbol id="port-a" viewBox="0 0 110 65"><rect class="metal" x="2" y="2" width="106" height="61" rx="6"/><rect class="socket" x="11" y="11" width="88" height="43" rx="2"/><path stroke="var(--tongue)" stroke-width="12" d="M20 42H90"/></symbol>
</defs>`;
function plug(type, x, y, angle = 0, scale = 1) {
    return `<g transform="translate(${x} ${y}) rotate(${angle}) scale(${scale})"><use href="#${type}" x="-55" y="-95" width="110" height="195"/></g>`;
}
function cable(x, scale = 1, left = 'usb-a', right = 'usb-a') {
    return `<g transform="translate(${x} 120) scale(${scale})"><path class="cord" d="M-86.36-86.79C-190-135 190-135 86.36-86.79"/>${plug(left, -125, 0, 24)}${plug(right, 125, 0, -24)}</g>`;
}
const art = {
    'connection-step1-cable-a-a': cable(500, 0.93),
    'connection-step1-cable-a-a-and-c-a':
        cable(255, 0.75, 'usb-c') +
        '<path stroke="var(--line)" stroke-width="2" d="M500 55V195"/>' +
        cable(745, 0.75),
    'connection-step1-cable-a-a-and-adapter':
        `<ellipse fill="var(--halo)" cx="190" cy="132" rx="95" ry="98"/><g transform="translate(190 121) rotate(24) scale(.85)"><use href="#adapter" x="-65" y="-95" width="130" height="195"/></g><path class="accent" d="M329 125H389M379 115L389 125 379 135"/>` +
        cable(670, 0.9),
    'connection-step2-plug-in-cable': `<rect x="180" y="30" width="640" height="190" rx="36" fill="var(--panel)" stroke="var(--line)" stroke-width="2"/><circle cx="281" cy="125" r="60" fill="var(--body)" stroke="var(--edge)" stroke-width="2"/><circle cx="281" cy="125" r="46" fill="none" stroke="var(--line)" stroke-width="2"/><path class="rib" d="M250 94Q281 70 312 94"/><rect x="394" y="65" width="374" height="120" rx="16" fill="var(--body)" stroke="var(--edge)" stroke-width="2"/><use href="#port-c" x="425" y="100" width="90" height="50"/><rect x="558" y="76" width="194" height="98" rx="16" fill="var(--halo)" stroke="var(--accent)" stroke-width="3"/><use href="#port-a" x="600" y="92" width="110" height="65"/><path class="cord" d="M654 250V192Q654 176 645 165"/><path class="body" d="M622 126H661Q677 126 677 142V174H625Q611 174 611 160V139Q611 126 622 126Z"/><path class="rib" d="M626 136H660M626 145H660M626 154H660"/><path class="accent" d="M854 124H790M800 114L790 124 800 134"/>`,
};
export function illustrations() {
    return Object.fromEntries(
        Object.entries(art).map(([name, body]) => [
            name,
            `<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="250" viewBox="0 0 1000 250">${defs}${body}</svg>\n`,
        ])
    );
}
if (process.argv[1] === fileURLToPath(import.meta.url)) {
    mkdirSync(output, { recursive: true });
    for (const [name, svg] of Object.entries(illustrations()))
        writeFileSync(`${output}${name}.svg`, svg);
}
