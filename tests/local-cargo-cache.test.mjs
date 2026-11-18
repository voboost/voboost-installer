import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync, spawnSync } from 'node:child_process';
import { validateCache } from '../scripts/local-cargo-cache.mjs';

const scratch = path.resolve(import.meta.dirname, '../build/tests');
fs.mkdirSync(scratch, { recursive: true });
const base = fs.mkdtempSync(path.join(scratch, 'cargo-cache-'));
process.on('exit', () => fs.rmSync(base, { recursive: true, force: true }));
const put = (p, text) => { fs.mkdirSync(path.dirname(p), {recursive:true}); fs.writeFileSync(p,text,{mode:0o755}); };
test('reject unsafe and overlapping caches', () => {
 const cache = path.join(base,'cache'); fs.mkdirSync(cache,{mode:0o700});
 assert.equal(validateCache(cache,[path.join(base,'repo')]),cache);
 for (const bad of ['relative', cache+'/../cache', base, cache+'/missing']) assert.throws(()=>validateCache(bad,[cache+'/repo']));
 fs.chmodSync(cache,0o777); assert.throws(()=>validateCache(cache,[])); fs.chmodSync(cache,0o700);
 const parent=path.join(base,'unsafe-parent'); fs.mkdirSync(parent,{mode:0o770}); fs.chmodSync(parent,0o770); fs.mkdirSync(parent+'/leaf',{mode:0o700}); assert.throws(()=>validateCache(parent+'/leaf',[]));
 const link=path.join(base,'link'); fs.symlinkSync(cache,link); assert.throws(()=>validateCache(link,[])); assert.throws(()=>validateCache(cache,[link+'/output/Voboost Installer.app']));
});
test('two architectures rebuild resources each run; cache survives success and failure', () => {
 const repo=path.join(base,'repo'), bin=path.join(base,'bin'), cache=path.join(base,'target'), log=path.join(base,'calls');
 fs.mkdirSync(cache,{mode:0o700});
 put(path.join(repo,'scripts/build-macos-universal-app.sh'),fs.readFileSync(new URL('../scripts/build-macos-universal-app.sh',import.meta.url),'utf8'));
 put(path.join(repo,'scripts/local-cargo-cache.mjs'),fs.readFileSync(new URL('../scripts/local-cargo-cache.mjs',import.meta.url),'utf8'));
 put(path.join(repo,'scripts/bundle-macos-icon.sh'),fs.readFileSync(new URL('../scripts/bundle-macos-icon.sh',import.meta.url),'utf8'));
 put(path.join(repo,'src-tauri/icons/icon.icns'),fs.readFileSync(new URL('../src-tauri/icons/icon.icns',import.meta.url)));
 // Keep this cache fixture independent of source binding, covered by source-build-guard.test.ts.
 put(path.join(repo,'src/build/corresponding-source.ts'),`const fs = require('node:fs');
const [command, repository, snapshot] = process.argv.slice(2);
if (!repository || !snapshot) throw new Error('Missing source guard fixture arguments');
if (command === 'snapshot-installer') fs.writeFileSync(snapshot, 'cache fixture source inputs\\n', { flag: 'wx' });
else if (command === 'check-installer') {
 if (fs.readFileSync(snapshot, 'utf8') !== 'cache fixture source inputs\\n') throw new Error('Source guard fixture snapshot differs');
} else throw new Error('Unexpected source guard fixture command');
`);
 put(path.join(repo,'package.json'),' {"version":"1.0.0-beta1"}'); put(path.join(repo,'src-tauri/tauri.conf.json'),'{"version":"1.0.0-beta1"}'); put(path.join(repo,'src-tauri/Cargo.toml'),'version = "1.0.0-beta1"\n');
 put(path.join(repo,'node_modules/.bin/vite'),'#!/bin/sh\nexit 0\n');
 put(path.join(bin,'uname'),'#!/bin/sh\necho Darwin\n');
 put(path.join(bin,'rustup'),'#!/bin/sh\nprintf "%s\\n" aarch64-apple-darwin x86_64-apple-darwin\n');
 put(path.join(bin,'node'),`#!/bin/sh\ncase "$1" in */run-build-resources.ts) mkdir -p "$VOBOOST_STAGED_RESOURCES_DIRECTORY"; printf 'voboost-adb-resources-v1\\nplatform\\tdarwin\\n' > "$VOBOOST_STAGED_RESOURCES_DIRECTORY/adb-resources-v1.txt"; exit 0;; esac\nexec '${process.execPath}' "$@"\n`);
 put(path.join(bin,'cargo'),'#!/bin/sh\nwhile test "$1" != --target; do shift; done\ntarget=$2\nprintf "%s %s %s\\n" "$target" "$CARGO_TARGET_DIR" "$VOBOOST_STAGED_RESOURCES_DIRECTORY" >> "$CALL_LOG"\nif test "${SIGNAL_CARGO-}" = yes; then kill -TERM "$PPID"; exit 0; fi\ntest "${FAIL_CARGO-}" != yes || exit 9\nmkdir -p "$CARGO_TARGET_DIR/$target/release"\nprintf \'#!/bin/sh\\nif [ "$1" = --adb-backend ]; then echo direct; fi\\nexit 0\\n\' > "$CARGO_TARGET_DIR/$target/release/voboost-installer"\nchmod +x "$CARGO_TARGET_DIR/$target/release/voboost-installer"\n');
 put(path.join(bin,'lipo'),'#!/bin/sh\nif test "$1" = -create; then while test "$1" != -output; do shift; done; printf "#!/bin/sh\\nexit 0\\n" > "$2"; exit; fi\ncase "$2" in *aarch64*) echo arm64;; *x86_64*) echo x86_64;; *) echo "arm64 x86_64";; esac\n');
 put(path.join(bin,'plutil'),'#!/bin/sh\nif test "$1" = -create; then : > "$3"; fi\nexit 0\n');
 const fixture=path.join(base,'public.fixture'); put(fixture,'public fixture'); const observation=path.join(base,'observation'); fs.mkdirSync(observation);
 const env={...process.env,VOBOOST_PRODUCT_VERSION:'1.0.0-beta1',PATH:bin+':'+process.env.PATH,CALL_LOG:log,VOBOOST_OBSERVATION_DIRECTORY:observation,VOBOOST_LOCAL_CARGO_TARGET_DIR:cache};
 for(const key of ['PRODUCT_MANIFEST_PUBLIC_KEY_PEM','RESTORE_PUBLIC_KEY_PEM','NATIVE_EXECUTABLE_PUBLIC_KEY_PEM','PRODUCT_MANIFEST_ROLE_FIXTURE_SIGNATURE','RESTORE_ROLE_FIXTURE_SIGNATURE','NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE']) env['VOBOOST_'+key]=fixture;
 for(let i=0;i<2;i++) {
 const output=path.join(base,'out'+i,'Voboost Installer.app'); execFileSync('/bin/sh',[path.join(repo,'scripts/build-macos-universal-app.sh'),output],{env});
 assert.deepEqual(fs.readFileSync(path.join(output,'Contents/Resources/icon.icns')),fs.readFileSync(new URL('../src-tauri/icons/icon.icns',import.meta.url)));
 assert.ok(fs.existsSync(output)); assert.ok(!fs.existsSync(output+'.build')); assert.ok(!fs.existsSync(output+'.partial')); assert.ok(!fs.existsSync(cache+'/.universal-app-build-lock'));
 }
 const calls=fs.readFileSync(log,'utf8').trim().split('\n'); assert.equal(calls.length,4); assert.match(calls[0],/aarch64.*arm64\/resources-staged/); assert.match(calls[1],/x86_64.*x86_64\/resources-staged/); assert.notEqual(calls[0],calls[2]);
 const failed=path.join(base,'fail','Voboost Installer.app'); assert.notEqual(spawnSync('/bin/sh',[path.join(repo,'scripts/build-macos-universal-app.sh'),failed],{env:{...env,FAIL_CARGO:'yes'}}).status,0);
 assert.ok(fs.existsSync(cache+'/aarch64-apple-darwin/release/voboost-installer')); assert.ok(!fs.existsSync(failed+'.build')); assert.ok(!fs.existsSync(failed+'.partial')); assert.ok(!fs.existsSync(cache+'/.universal-app-build-lock'));
 const interrupted=path.join(base,'interrupted','Voboost Installer.app'); const beforeSignal=fs.readFileSync(log,'utf8').trim().split('\n').length; assert.equal(spawnSync('/bin/sh',[path.join(repo,'scripts/build-macos-universal-app.sh'),interrupted],{env:{...env,SIGNAL_CARGO:'yes'}}).status,143); assert.equal(fs.readFileSync(log,'utf8').trim().split('\n').length,beforeSignal+1); assert.ok(!fs.existsSync(interrupted)); assert.ok(!fs.existsSync(interrupted+'.build')); assert.ok(!fs.existsSync(interrupted+'.partial')); assert.ok(!fs.existsSync(cache+'/.universal-app-build-lock'));
 const fresh=path.join(base,'fresh','Voboost Installer.app'); const freshEnv={...env}; delete freshEnv.VOBOOST_LOCAL_CARGO_TARGET_DIR; execFileSync('/bin/sh',[path.join(repo,'scripts/build-macos-universal-app.sh'),fresh],{env:freshEnv}); assert.ok(!fs.existsSync(fresh+'.build')); assert.match(fs.readFileSync(log,'utf8').trim().split('\n').at(-1),/fresh\/Voboost Installer.app.build\/target/);
 fs.mkdirSync(cache+'/.universal-app-build-lock'); assert.notEqual(spawnSync('/bin/sh',[path.join(repo,'scripts/build-macos-universal-app.sh'),failed],{env}).status,0); assert.ok(fs.existsSync(cache+'/.universal-app-build-lock'));
});
