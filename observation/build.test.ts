import { inflateRawSync } from 'node:zlib';
import { execFileSync, spawnSync } from 'node:child_process';
import { strict as assert } from 'node:assert';
import {
    mkdirSync,
    writeFileSync,
    existsSync,
    readlinkSync,
    mkdtempSync,
    readFileSync,
    rmSync,
    symlinkSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import {
    auditApi28,
    dexDefinitions,
    prepareObservation,
    regular,
} from '../src/build/observation-helper.ts';

const project = new URL('../', import.meta.url);
const sdk = process.env.ANDROID_SDK_ROOT ?? '';
const jdk = process.env.JAVA_HOME ?? '';

test('real compiler produces identical closed DEX inputs and bounded provenance', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-observation-test-'));
    try {
        prepareObservation(join(temp, 'first'), sdk, jdk);
        prepareObservation(join(temp, 'second'), sdk, jdk);
        const first = readFileSync(join(temp, 'first/helper.jar'));
        assert.deepEqual(first, readFileSync(join(temp, 'second/helper.jar')));
        // The canonical writer emits exactly one deterministic DEFLATE ZIP entry named classes.dex.
        assert.equal(first.readUInt32LE(0), 0x04034b50);
        assert.equal(first.readUInt16LE(8), 8);
        assert.equal(first.subarray(30, 41).toString(), 'classes.dex');
        const dex = inflateRawSync(first.subarray(41, 41 + first.readUInt32LE(18)));
        assert.deepEqual(dexDefinitions(dex).sort(), [
            'Lru/voboost/installer/observation/Main$1;',
            'Lru/voboost/installer/observation/Main$2;',
            'Lru/voboost/installer/observation/Main$3;',
            'Lru/voboost/installer/observation/Main$4;',
            'Lru/voboost/installer/observation/Main$5;',
            'Lru/voboost/installer/observation/Main$Capture;',
            'Lru/voboost/installer/observation/Main$Gesture;',
            'Lru/voboost/installer/observation/Main$Preflight;',
            'Lru/voboost/installer/observation/Main$Window;',
            'Lru/voboost/installer/observation/Main;',
            'Lru/voboost/installer/observation/PackageInventory;',
            'Lru/voboost/installer/observation/WindowMetadata;',
            'Lru/voboost/installer/observation/Xml;',
        ]);
        const provenance = JSON.parse(readFileSync(join(temp, 'first/provenance.json'), 'utf8'));
        assert.equal(provenance.minApi, 28);
        assert.equal(provenance.compileApi, 34);
        assert.equal(provenance.reproducibleCleanBuilds, 2);
        assert.equal(provenance.size, first.length);
        const inventory = readFileSync(join(temp, 'first/helper-manifest.txt'), 'utf8')
            .trimEnd()
            .split('\n');
        assert.equal(inventory.length, 14);
        assert.deepEqual(
            inventory.slice(3).map((line) => line.split('\t')[0]),
            [
                'observation/src/ru/voboost/installer/observation/Main.java',
                'observation/src/ru/voboost/installer/observation/Xml.java',
                'observation/src/ru/voboost/installer/observation/WindowMetadata.java',
                'observation/src/ru/voboost/installer/observation/PackageInventory.java',
                'observation/stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java',
                'observation/stubs/android/os/Debug.java',
                'observation/stubs/android/view/accessibility/AccessibilityInteractionClient.java',
                'observation/stubs/android/app/ActivityThread.java',
                'observation/stubs/android/content/pm/IPackageManager.java',
                'observation/stubs/android/content/pm/ParceledListSlice.java',
                'src/build/observation-helper.ts',
            ]
        );
        assert.deepEqual(
            readFileSync(join(temp, 'first/provenance.json')),
            readFileSync(join(temp, 'second/provenance.json'))
        );
        symlinkSync(join(temp, 'first/helper.jar'), join(temp, 'linked.jar'));
        assert.throws(() => regular(join(temp, 'linked.jar')));
        assert.throws(() => prepareObservation(join(temp, 'bad'), temp, jdk));
        symlinkSync(join(temp, 'first'), join(temp, 'linked-output'));
        assert.throws(
            () => prepareObservation(join(temp, 'linked-output'), sdk, jdk),
            /unsafe observation output/
        );
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('API audit rejects a platform34-only window geometry method and empty reference scans', () => {
    const api = readFileSync(join(sdk, 'platforms/android-34/data/api-versions.xml'), 'utf8');
    assert.throws(() => auditApi28(api, ''), /too few references/);
    const capability =
        'Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.getCapabilities:()I';
    assert.doesNotThrow(() => auditApi28(api, Array(30).fill(capability).join('\n')));
    const cache = 'android/view/accessibility/AccessibilityInteractionClient';
    for (const method of ['getInstance:()Landroid/view/accessibility/AccessibilityInteractionClient;', 'clearCache:()V'])
        assert.doesNotThrow(() => auditApi28(api, [...Array(30).fill(capability), `Methodref #1.#2 // ${cache}.${method}`].join('\n')));
    for (const method of ['clearCache:(I)V', 'getInstance:(I)Landroid/view/accessibility/AccessibilityInteractionClient;', 'performAccessibilityAction:()V'])
        assert.throws(() => auditApi28(api, `Methodref #1.#2 // ${cache}.${method}`), /post-28 Android class/);
    const activeRoot =
        'Methodref #1.#2 // android/app/UiAutomation.getRootInActiveWindow:()Landroid/view/accessibility/AccessibilityNodeInfo;';
    assert.doesNotThrow(() =>
        auditApi28(api, [...Array(30).fill(capability), activeRoot].join('\n'))
    );
    for (const forbidden of [
        'Methodref #1.#2 // android/app/UiAutomation.executeShellCommand:(Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;',
    ])
        assert.throws(() => auditApi28(api, forbidden), /unapproved observation API/);
    assert.throws(
        () => auditApi28(api, activeRoot.replace(':()', ':(I)')),
        /unverified API28 member/
    );

    assert.throws(
        () =>
            auditApi28(
                api,
                'Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.setCapabilities:(I)V'
            ),
        /unapproved observation API|unverified API28 member/
    );

    assert.throws(
        () =>
            auditApi28(
                api,
                'Methodref #1.#2 // android/view/accessibility/AccessibilityNodeInfo.performAction:(I)Z'
            ),
        /unapproved observation API/
    );
    assert.throws(
        () =>
            auditApi28(
                api,
                'Methodref #1.#2 // java/lang/Runtime.exec:(Ljava/lang/String;)Ljava/lang/Process;'
            ),
        /forbidden helper/
    );
    assert.throws(
        () =>
            auditApi28(
                api,
                'Methodref #1.#2 // android/view/accessibility/AccessibilityNodeInfo.getBoundsInWindow:(Landroid/graphics/Rect;)V'
            ),
        /post-28 Android API/
    );
});

test('API audit approves only the public Os.kill(int, int) signature for ANR diagnostics', () => {
    const api = readFileSync(join(sdk, 'platforms/android-34/data/api-versions.xml'), 'utf8');
    const baseline = Array(30).fill(
        'Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.getCapabilities:()I'
    );
    const reference = (member: string): string =>
        [...baseline, `Methodref #1.#2 // android/system/Os.${member}`].join('\n');
    assert.doesNotThrow(() => auditApi28(api, reference('kill:(II)V')));
    for (const member of [
        'kill:(I)V',
        'kill:(II)I',
        'kill:(JI)V',
        'killpg:(II)V',
        'execv:(Ljava/lang/String;[Ljava/lang/String;)V',
    ]) {
        assert.throws(() => auditApi28(api, reference(member)), /unapproved observation API/);
    }
    const futureApi = api.replace('name="kill(II)V"', 'name="kill(II)V" since="29"');
    assert.notEqual(futureApi, api);
    assert.throws(() => auditApi28(futureApi, reference('kill:(II)V')), /post-28 Android API/);
    const missingApi = api.replace(/<method name="kill\(II\)V"[^>]*\/>/, '');
    assert.notEqual(missingApi, api);
    assert.throws(() => auditApi28(missingApi, reference('kill:(II)V')), /unverified API28 member/);
});

test('production UTF-8 serializer reproduces the maintained host-only multiwindow fixture', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-xml-test-'));
    try {
        const executable = (name: string): string =>
            join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        execFileSync(executable('javac'), [
            '--release',
            '8',
            '-encoding',
            'UTF-8',
            '-d',
            temp,
            new URL('observation/src/ru/voboost/installer/observation/Xml.java', project).pathname,
            new URL('observation/src/ru/voboost/installer/observation/WindowMetadata.java', project)
                .pathname,
            new URL('observation/tests/Fixture.java', project).pathname,
        ]);
        const bytes = execFileSync(executable('java'), ['-cp', temp, 'Fixture']);
        for (const invalid of ['control', 'surrogate', 'oversize']) {
            assert.throws(() =>
                execFileSync(executable('java'), ['-cp', temp, 'Fixture', invalid], {
                    stdio: ['ignore', 'pipe', 'pipe'],
                })
            );
        }
        assert.deepEqual(
            bytes,
            readFileSync(new URL('observation/fixtures/windows-v1.xml', project))
        );
        assert.match(bytes.toString('utf8'), /text="A &amp; B"/);
        assert.match(
            bytes.toString('utf8'),
            /id="21"[^>]*root-status="unavailable" root-package=""><\/window>/
        );
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('helper reports bounded actual errno and preserves foreign files before ownership', () => {
    const stderrLines = (bytes: Buffer): string[] => {
        const lines = bytes.toString().trim().split('\n');
        if (
            process.env.JAVA_TOOL_OPTIONS &&
            lines[0] === `Picked up JAVA_TOOL_OPTIONS: ${process.env.JAVA_TOOL_OPTIONS}`
        )
            lines.shift();
        return lines;
    };

    const temp = mkdtempSync(join(tmpdir(), 'voboost-helper-ownership-'));
    const executable = (name: string): string =>
        join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
    try {
        const host = join(temp, 'host');
        const stub = join(temp, 'stub');
        const classes = join(temp, 'classes');
        mkdirSync(join(host, 'android/os'), { recursive: true });
        mkdirSync(join(host, 'android/system'), { recursive: true });
        mkdirSync(stub);
        mkdirSync(classes);
        writeFileSync(
            join(host, 'android/os/SystemClock.java'),
            'package android.os; public final class SystemClock { public static long now; public static long uptimeMillis() { return now++; } }'
        );
        writeFileSync(
            join(host, 'android/os/Process.java'),
            'package android.os; public final class Process { public static int myUid() { return 42; } }'
        );
        writeFileSync(
            join(host, 'android/system/ErrnoException.java'),
            'package android.system; public final class ErrnoException extends Exception { public final String functionName; public final int errno; public ErrnoException(String name, int code) { functionName = name; errno = code; } public String getMessage() { return functionName + " failed: host fixture"; } }'
        );
        writeFileSync(
            join(host, 'DiagnosticFixture.java'),
            `
import android.system.ErrnoException;
public class DiagnosticFixture {
    public static void main(String[] args) throws Exception {
        java.lang.reflect.Method method = Class.forName("ru.voboost.installer.observation.Main")
            .getDeclaredMethod("diagnostic", String.class, String.class, Throwable.class);
        method.setAccessible(true);
        method.invoke(null, "publish-link", "exception", new ErrnoException("link", 13));
        method.invoke(null, "publish-sync", "exception", new java.io.IOException(new ErrnoException("fsync", 5)));
        method.invoke(null, "publish-open", "exception", new ErrnoException("open\\nforged=true", 17));
        method.invoke(null, "publish-write", "exception", new java.io.IOException("private payload"));
    }
}`
        );
        execFileSync(executable('javac'), [
            '--release',
            '8',
            '-d',
            host,
            join(host, 'android/os/SystemClock.java'),
            join(host, 'android/os/Process.java'),
            join(host, 'android/system/ErrnoException.java'),
            join(host, 'DiagnosticFixture.java'),
        ]);
        const android = join(sdk, 'platforms/android-34/android.jar');
        execFileSync(executable('javac'), [
            '--release',
            '8',
            '-cp',
            android,
            '-d',
            stub,
            new URL(
                'observation/stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java',
                project
            ).pathname,
            new URL('observation/stubs/android/os/Debug.java', project).pathname,
            new URL('observation/stubs/android/view/accessibility/AccessibilityInteractionClient.java', project).pathname,
            new URL('observation/stubs/android/app/ActivityThread.java', project).pathname,
            new URL('observation/stubs/android/content/pm/IPackageManager.java', project).pathname,
            new URL('observation/stubs/android/content/pm/ParceledListSlice.java', project).pathname,
        ]);
        execFileSync(executable('javac'), [
            '--release',
            '8',
            '-cp',
            [stub, android].join(process.platform === 'win32' ? ';' : ':'),
            '-d',
            classes,
            ...['Main.java', 'Xml.java', 'WindowMetadata.java', 'PackageInventory.java'].map(
                (name) =>
                    new URL('observation/src/ru/voboost/installer/observation/' + name, project)
                        .pathname
            ),
            new URL('observation/tests/AnrContract.java', project).pathname,
        ]);
        const anrContracts = execFileSync(
            executable('java'),
            [
                '-cp',
                [classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
                'AnrContract',
                join(temp, 'anr-bounded-read.fixture'),
            ],
            { encoding: 'utf8' }
        );
        assert.match(anrContracts, /Actual Main closed mode, stat parsing, bounded reads: PASS/);
        const sources: Record<string, string> = {
            'android/system/StructStat.java':
                'package android.system; public class StructStat { public int st_uid=0; public int st_mode=0100600; }',
            'android/system/OsConstants.java':
                'package android.system; public class OsConstants { public static int O_WRONLY=1,O_CREAT=64,O_EXCL=128,O_NOFOLLOW=131072,O_CLOEXEC=524288; public static boolean S_ISREG(int mode){return (mode & 0170000)==0100000;} }',
            'android/system/Os.java': `package android.system;
import java.io.*; import java.nio.file.*;
public class Os {
 public static boolean fail; public static int links; public static RandomAccessFile retained;
 public static FileDescriptor open(String path,int flags,int mode)throws Exception {
  if((flags & 128)==0 || (flags & 131072)==0)throw new AssertionError("missing exclusive/no-follow");
  Files.createFile(Paths.get(path)); retained=new RandomAccessFile(path,"rw"); return retained.getFD();
 }
 public static StructStat fstat(FileDescriptor fd)throws Exception {
  if(fail){retained.writeUTF("partial private payload");throw new IOException("fstat fixture");}
  return new StructStat();
 }
 public static void link(String from,String to)throws ErrnoException {links++;throw new ErrnoException("link",13);}
}`,
            'PublicationFixture.java': `import java.lang.reflect.*; import java.io.*; import java.nio.file.*;
public class PublicationFixture {
 public static void main(String[] args)throws Exception {
  Class<?> main=Class.forName("ru.voboost.installer.observation.Main");
  Method publish=main.getDeclaredMethod("publish",String.class,ByteArrayOutputStream.class);publish.setAccessible(true);
  Field deadline=main.getDeclaredField("deadline");deadline.setAccessible(true);deadline.setLong(null,Long.MAX_VALUE);
  ByteArrayOutputStream bytes=new ByteArrayOutputStream();bytes.write("body".getBytes("UTF-8"));
  android.system.Os.fail=args[0].equals("failure");
  try { publish.invoke(null,"header",bytes); if(!args[0].equals("success"))throw new AssertionError("unexpected success"); }
  catch(InvocationTargetException e){if(args[0].equals("success"))throw e;}
  if(android.system.Os.links!=0)throw new AssertionError("requires forbidden link");
  if(args[0].equals("success")&&!new String(Files.readAllBytes(Paths.get("snapshot.xml")),"UTF-8").equals("headerbody</ui-snapshot>\\n"))throw new AssertionError("bytes");
  if(args[0].equals("failure")&&Files.exists(Paths.get("snapshot.xml")))throw new AssertionError("owned partial remains");
 }
}`,

            'android/accessibilityservice/AccessibilityServiceInfo.java': `package android.accessibilityservice;
public class AccessibilityServiceInfo { public static int FLAG_REPORT_VIEW_IDS=16,FLAG_INCLUDE_NOT_IMPORTANT_VIEWS=2,FLAG_RETRIEVE_INTERACTIVE_WINDOWS=64; public int flags; public int capabilities; public int getCapabilities(){return capabilities;} }`,
            'ServiceFixture.java': `import java.lang.reflect.*; import android.accessibilityservice.AccessibilityServiceInfo;
public class ServiceFixture {
 public static void main(String[] args)throws Exception{
  Method diagnostic=Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod("serviceDiagnostic",String.class,AccessibilityServiceInfo.class);
  diagnostic.setAccessible(true); AccessibilityServiceInfo info=new AccessibilityServiceInfo();
  info.flags=65554|0x20000000;info.capabilities=1;
  Method flags=Class.forName("ru.voboost.installer.observation.Main").getDeclaredMethod("observeFlags",AccessibilityServiceInfo.class);flags.setAccessible(true);flags.invoke(null,info);
  if(info.flags!=(65554|0x20000000|82)||info.capabilities!=1)throw new AssertionError("lost intrinsic flags");
  info.flags=0;diagnostic.invoke(null,"initial",info);
  info.flags=82;info.capabilities=5;diagnostic.invoke(null,"after-set",info);
  diagnostic.invoke(null,"after-set",null);
  if(info.flags!=82||info.capabilities!=5)throw new AssertionError("diagnostic changed service");
 }
}`,

            'android/graphics/Rect.java':
                'package android.graphics; public class Rect { public int left, top, right, bottom; }',
            'android/view/accessibility/AccessibilityNodeInfo.java':
                'package android.view.accessibility; public class AccessibilityNodeInfo { public static int recycled; public int id=7; public int getWindowId(){return id;} public CharSequence getPackageName(){return "host.owner";} public void recycle(){recycled++;} }',
            'android/view/accessibility/AccessibilityWindowInfo.java': `package android.view.accessibility;
public class AccessibilityWindowInfo {
 public static int recycled; public int id=7;
 public int getId(){return id;} public int getType(){return id==8&&android.app.UiAutomation.scenario.equals("init-other-display")?1:-1;} public int getLayer(){return -3;}
 public boolean isActive(){return false;} public boolean isFocused(){return !android.app.UiAutomation.scenario.equals("init-other-display")&&id==8&&(android.app.UiAutomation.scenario.startsWith("init-")||(android.app.UiAutomation.scenario.equals("ready")||android.app.UiAutomation.scenario.equals("subscription-refresh")||android.app.UiAutomation.scenario.equals("subscription-inactive"))&&android.app.UiAutomation.reads>=3);}
 public boolean isAccessibilityFocused(){return false;} public CharSequence getTitle(){return "";}
 public void getBoundsInScreen(android.graphics.Rect r){} public AccessibilityNodeInfo getRoot(){return new AccessibilityNodeInfo();}
 public void recycle(){recycled++;}
}`,
            'android/app/UiAutomation.java': `package android.app;
import android.view.accessibility.AccessibilityWindowInfo; import java.util.*;
public class UiAutomation {
 public static String scenario; public static int reads,rootReads; public static boolean rootReady,earlyWindowDemand;
 public static java.util.List<Integer> writes=new java.util.ArrayList<>();
 private android.accessibilityservice.AccessibilityServiceInfo service=new android.accessibilityservice.AccessibilityServiceInfo();
 public UiAutomation(){service.flags=scenario!=null&&scenario.startsWith("init-")?65554|0x20000000:65618;service.capabilities=15;}
 public android.accessibilityservice.AccessibilityServiceInfo getServiceInfo(){return "init-service-missing".equals(scenario)?null:service;}
 public void setServiceInfo(android.accessibilityservice.AccessibilityServiceInfo info){if(scenario.startsWith("init-")&&(info.flags&64)!=0&&!rootReady&&!scenario.equals("init-flags-required"))earlyWindowDemand=true;writes.add(info.flags);}
 public android.view.accessibility.AccessibilityNodeInfo getRootInActiveWindow(){rootReads++;if(scenario.equals("init-flags-required")&&writes.isEmpty()){android.os.SystemClock.now+=100;return null;}if(scenario.equals("init-error"))throw new IllegalArgumentException("host API fault");if(scenario.equals("init-missing")){android.os.SystemClock.now+=30;return null;}if(scenario.equals("init-late")&&rootReads<3)return null;rootReady=true;android.view.accessibility.AccessibilityNodeInfo root=new android.view.accessibility.AccessibilityNodeInfo();root.id=scenario.equals("init-invalid")?-1:scenario.equals("init-other-display")?42:8;return root;}

 public List<AccessibilityWindowInfo> getWindows(){
  reads++; if(scenario.equals("init-other-display"))android.os.SystemClock.now+=100; if(scenario.startsWith("init-")&&(earlyWindowDemand||!rootReady))return Collections.emptyList(); if(scenario.equals("null"))return null;
  if(scenario.equals("empty")||scenario.equals("after-empty")||(scenario.equals("subscription-refresh")&&writes.size()<2)||(scenario.equals("ready")&&reads==1))return Collections.emptyList();
  if(scenario.equals("read-deadline"))android.os.SystemClock.now=1001;
  if(scenario.equals("subscription-inactive")&&writes.size()<2)return java.util.Arrays.asList(new AccessibilityWindowInfo());
  List<AccessibilityWindowInfo> result=new ArrayList<>();
  for(int i=0;i<(scenario.startsWith("init-")?2:scenario.equals("limit")?65:(scenario.equals("ready")||scenario.equals("subscription-refresh")||scenario.equals("subscription-inactive"))&&reads>=3?2:1);i++){AccessibilityWindowInfo w=new AccessibilityWindowInfo();w.id=7+i;result.add(w);} return result;
 }
}`,
            'InitialRootFixture.java': `import java.lang.reflect.*;
import android.app.UiAutomation;import android.os.SystemClock;import android.view.accessibility.AccessibilityNodeInfo;
public final class InitialRootFixture {
 static Class<?> main;static Field field(String name)throws Exception{Field f=main.getDeclaredField(name);f.setAccessible(true);return f;}
 public static void main(String[] args)throws Exception{
  main=Class.forName("ru.voboost.installer.observation.Main");Method prepare=main.getDeclaredMethod("prepareWindowObservation",UiAutomation.class);prepare.setAccessible(true);
  Method windows=main.getDeclaredMethod("windows",UiAutomation.class,boolean.class);windows.setAccessible(true);Method recycle=main.getDeclaredMethod("recycle",java.util.List.class);recycle.setAccessible(true);
  for(String mode:new String[]{"init-late","init-ready","init-flags-required","init-other-display","init-missing","init-invalid","init-error","init-service-missing"}){
   UiAutomation.scenario=mode;UiAutomation.rootReads=0;UiAutomation.reads=0;UiAutomation.rootReady=false;UiAutomation.earlyWindowDemand=false;UiAutomation.writes.clear();AccessibilityNodeInfo.recycled=0;SystemClock.now=0;
   long deadline=mode.equals("init-missing")?100:1000;field("deadline").setLong(null,deadline);field("windowReads").setInt(null,0);
   UiAutomation automation=new UiAutomation();boolean expected=mode.equals("init-late")||mode.equals("init-ready")||mode.equals("init-flags-required")||mode.equals("init-other-display");
   try{
    prepare.invoke(null,automation);if(!expected)throw new AssertionError("accepted missing/invalid root:"+mode);
    if(UiAutomation.earlyWindowDemand||(mode.equals("init-flags-required")?UiAutomation.rootReads<2:UiAutomation.rootReads!=(mode.equals("init-late")?3:1)))throw new AssertionError("windows enabled before real root connection");
    if(AccessibilityNodeInfo.recycled!=1)throw new AssertionError("probe root leaked");
    if(!UiAutomation.writes.equals(java.util.Arrays.asList(65618|0x20000000))||automation.getServiceInfo().getCapabilities()!=15)throw new AssertionError("intrinsic flags/capabilities changed");
    java.util.List<?> result=(java.util.List<?>)windows.invoke(null,automation,true);if(result.size()!=2||UiAutomation.reads!=1)throw new AssertionError("not a fresh complete inventory");recycle.invoke(null,result);
    if(AccessibilityNodeInfo.recycled!=3)throw new AssertionError("window roots leaked");
    if(mode.equals("init-other-display")){
     Field focused=result.get(1).getClass().getDeclaredField("focused");focused.setAccessible(true);if(focused.getBoolean(result.get(1)))throw new AssertionError("foreign focus promoted");
     UiAutomation.scenario="other-display-no-app";
     try{windows.invoke(null,automation,false);throw new AssertionError("unclassified root replaced application witness");}catch(InvocationTargetException rejected){if(!(rejected.getCause() instanceof IllegalStateException))throw rejected;}
    }
   }catch(InvocationTargetException failure){
    if(expected)throw failure;
    if(mode.equals("init-error")?!(failure.getCause() instanceof IllegalArgumentException):!(failure.getCause() instanceof IllegalStateException))throw failure;
    if(!UiAutomation.writes.isEmpty()||UiAutomation.reads!=0)throw new AssertionError("observed windows after failed prerequisite");
    if(mode.equals("init-invalid")&&AccessibilityNodeInfo.recycled!=1)throw new AssertionError("invalid probe leaked");
   }
   if(field("deadline").getLong(null)!=deadline)throw new AssertionError("deadline extended");System.out.println(mode+" passed");
  }
 }
}`,
            'ReadinessFixture.java': `import java.lang.reflect.*;
import android.app.UiAutomation; import android.os.SystemClock; import android.view.accessibility.AccessibilityWindowInfo;
public class ReadinessFixture {
 static Class<?> main;
 static Field field(String name)throws Exception{Field f=main.getDeclaredField(name);f.setAccessible(true);return f;}
 public static void main(String[] args)throws Exception{
  main=Class.forName("ru.voboost.installer.observation.Main");
  Method windows=main.getDeclaredMethod("windows",UiAutomation.class,boolean.class);windows.setAccessible(true);
  Method diagnostic=main.getDeclaredMethod("diagnostic",String.class,String.class,Throwable.class);diagnostic.setAccessible(true);
  for(String scenario:new String[]{"ready","subscription-refresh","subscription-inactive","null","limit","after-empty","empty","read-deadline","partial","after-partial"}){
   UiAutomation.scenario=scenario;UiAutomation.reads=0;UiAutomation.writes.clear();SystemClock.now=0;AccessibilityWindowInfo.recycled=0;
   field("windowReads").setInt(null,0);field("windowCount").setInt(null,0);
   field("deadline").setLong(null,(scenario.equals("empty")||scenario.equals("partial"))?100:1000);
   try{
    java.util.List<?> result=(java.util.List<?>)windows.invoke(null,new UiAutomation(),!scenario.startsWith("after-"));
    if(!(scenario.equals("ready")||scenario.equals("subscription-refresh")||scenario.equals("subscription-inactive"))||result.size()!=2||UiAutomation.reads!=3)throw new AssertionError("invalid success");
    Object window=result.get(0);
    for(Object retained:result){
     Field owner=retained.getClass().getDeclaredField("rootPackage");owner.setAccessible(true);
     if(!owner.get(retained).equals("host.owner"))throw new AssertionError("root owner changed");
    }
    Field focus=window.getClass().getDeclaredField("focused");focus.setAccessible(true);
    if(focus.getBoolean(window))throw new AssertionError("inactive window replaced");
    for(String name:new String[]{"type","layer"}){
     Field f=window.getClass().getDeclaredField(name);f.setAccessible(true);
     if(f.getInt(window)!=(name.equals("type")?-1:-3))throw new AssertionError("metadata changed");
    }
    Method recycle=main.getDeclaredMethod("recycle",java.util.List.class);recycle.setAccessible(true);recycle.invoke(null,result);
   }catch(InvocationTargetException failure){
    if(scenario.equals("ready")||scenario.equals("subscription-refresh")||scenario.equals("subscription-inactive")||!(failure.getCause() instanceof IllegalStateException))throw failure;
    String expected=scenario.equals("null")?"window-list-null":scenario.equals("limit")?"window-list-limit":scenario.equals("after-empty")?"window-list-empty":scenario.equals("after-partial")?"window-readiness-unavailable":"deadline";
    if(!field("reason").get(null).equals(expected))throw new AssertionError(scenario+":"+field("reason").get(null));
    if((scenario.equals("empty")||scenario.equals("partial"))?UiAutomation.reads<2:UiAutomation.reads!=1)throw new AssertionError("unexpected retry:"+UiAutomation.reads);
    diagnostic.invoke(null,"host-"+scenario,expected,failure.getCause());
   }
   int recycled=scenario.equals("subscription-inactive")?4:scenario.equals("limit")?65:scenario.equals("subscription-refresh")?2:scenario.equals("ready")?3:scenario.equals("partial")?UiAutomation.reads:scenario.equals("read-deadline")||scenario.equals("after-partial")?1:0;
   if(AccessibilityWindowInfo.recycled!=recycled)throw new AssertionError("lost references:"+scenario);
   if(field("deadline").getLong(null)!=((scenario.equals("empty")||scenario.equals("partial"))?100:1000))throw new AssertionError("extended deadline");
   if((scenario.equals("subscription-refresh")||scenario.equals("subscription-inactive"))&&!UiAutomation.writes.equals(java.util.Arrays.asList(65554,65618)))throw new AssertionError("subscription flags changed");
   if(UiAutomation.writes.size()>2||scenario.startsWith("after-")&&!UiAutomation.writes.isEmpty())throw new AssertionError("unexpected subscription refresh");
   System.out.println(scenario+" passed");
  }
 }
}`,
        };
        for (const [name, source] of Object.entries(sources)) {
            mkdirSync(join(host, name, '..'), { recursive: true });
            writeFileSync(join(host, name), source);
        }
        execFileSync(executable('javac'), [
            '--release',
            '8',
            '-cp',
            [host, android].join(process.platform === 'win32' ? ';' : ':'),
            '-d',
            host,
            ...Object.keys(sources).map((name) => join(host, name)),
        ]);
        for (const scenario of ['success', 'failure', 'existing', 'symlink']) {
            const cwd = join(temp, 'publication-' + scenario);
            mkdirSync(cwd);
            const foreign = join(cwd, 'foreign');
            writeFileSync(foreign, 'preserve');
            if (scenario === 'existing') writeFileSync(join(cwd, 'snapshot.xml'), 'existing');
            if (scenario === 'symlink') symlinkSync(foreign, join(cwd, 'snapshot.xml'));
            const result = spawnSync(
                executable('java'),
                [
                    '-cp',
                    [host, classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
                    'PublicationFixture',
                    scenario,
                ],
                { cwd }
            );
            assert.equal(result.status, 0, result.stderr.toString());
            assert.equal(result.stdout.length, 0);
            if (scenario === 'existing')
                assert.equal(readFileSync(join(cwd, 'snapshot.xml'), 'utf8'), 'existing');
            if (scenario === 'symlink')
                assert.equal(readlinkSync(join(cwd, 'snapshot.xml')), foreign);
            assert.equal(readFileSync(foreign, 'utf8'), 'preserve');
        }
        const initialRoot = spawnSync(executable('java'), [
            '-cp',
            [host, classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
            'InitialRootFixture',
        ]);
        assert.equal(initialRoot.status, 0, initialRoot.stderr.toString());
        assert.equal(initialRoot.stdout.toString().trim().split('\n').length, 8);
        assert.match(initialRoot.stdout.toString(), /init-other-display passed/);
        assert.match(initialRoot.stderr.toString(), /active-root-outside-default-display/);
        assert.match(initialRoot.stdout.toString(), /init-flags-required passed/);
        assert.match(initialRoot.stderr.toString(), /phase=root-fallback/);
        const readiness = spawnSync(executable('java'), [
            '-cp',
            [host, classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
            'ReadinessFixture',
        ]);
        assert.equal(readiness.status, 0, readiness.stderr.toString());
        assert.equal(readiness.stdout.toString().trim().split('\n').length, 10);
        assert.match(readiness.stdout.toString(), /subscription-refresh passed/);
        assert.match(readiness.stdout.toString(), /subscription-inactive passed/);
        assert.match(readiness.stderr.toString(), /window-subscription-refreshed/);
        assert.match(readiness.stderr.toString(), /host-null .*windows=-1 window-reads=1/);
        assert.match(readiness.stderr.toString(), /host-limit .*windows=65 window-reads=1/);
        assert.match(readiness.stderr.toString(), /host-after-empty .*windows=0 window-reads=1/);
        assert.match(
            readiness.stderr.toString(),
            /host-empty .*reason=deadline .*windows=0 window-reads=[1-9][0-9]*/
        );
        assert.match(
            readiness.stderr.toString(),
            /host-read-deadline .*reason=deadline .*windows=1 window-reads=1/
        );
        const service = spawnSync(executable('java'), [
            '-cp',
            [host, classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
            'ServiceFixture',
        ]);
        assert.equal(service.status, 0, service.stderr.toString());
        assert.deepEqual(stderrLines(service.stderr), [
            'ui-observation service phase=initial present=true flags=0 capabilities=1',
            'ui-observation service phase=after-set present=true flags=82 capabilities=5',
            'ui-observation service phase=after-set present=false flags=unavailable capabilities=unavailable',
        ]);
        const diagnostic = spawnSync(executable('java'), [
            '-cp',
            [host, classes, stub, android].join(process.platform === 'win32' ? ';' : ':'),
            'DiagnosticFixture',
        ]);
        assert.equal(diagnostic.status, 0);
        const lines = stderrLines(diagnostic.stderr);
        assert.equal(lines.length, 4);
        assert.match(lines[0], /stage=publish-link .*syscall=link errno=13/);
        assert.match(lines[1], /stage=publish-sync .*syscall=fsync errno=5/);
        assert.match(lines[2], /stage=publish-open .*syscall=unavailable errno=17/);
        assert.match(lines[3], /stage=publish-write .*syscall=none errno=none/);
        assert.doesNotMatch(diagnostic.stderr.toString(), /forged|private payload/);
        for (const linked of [false, true]) {
            const cwd = join(temp, linked ? 'links' : 'files');
            mkdirSync(cwd);
            const foreign = join(cwd, 'foreign');
            writeFileSync(foreign, 'preserve foreign bytes');
            for (const name of ['snapshot.partial', 'snapshot.xml']) {
                if (linked) symlinkSync(foreign, join(cwd, name));
                else writeFileSync(join(cwd, name), 'pre-existing');
            }
            for (const modeArgs of [[], ['anr-server-stack']]) {
                const run = spawnSync(
                    executable('java'),
                    [
                        '-cp',
                        [host, classes, stub, android].join(
                            process.platform === 'win32' ? ';' : ':'
                        ),
                        'ru.voboost.installer.observation.Main',
                        ...modeArgs,
                    ],
                    { cwd }
                );
                assert.equal(run.status, 1);
                assert.match(
                    run.stderr.toString(),
                    /ui-observation stage=platform reason=uid=42; expected=0/
                );
            }
            for (const name of ['snapshot.partial', 'snapshot.xml']) {
                assert.ok(existsSync(join(cwd, name)));
                if (linked) assert.equal(readlinkSync(join(cwd, name)), foreign);
                else assert.equal(readFileSync(join(cwd, name), 'utf8'), 'pre-existing');
            }
            assert.equal(readFileSync(foreign, 'utf8'), 'preserve foreign bytes');
        }
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('hidden API diagnostic allowlist is exactly two Android9 stack methods', () => {
    const api = readFileSync(join(sdk, 'platforms/android-34/data/api-versions.xml'), 'utf8');
    const prefix = Array(30).fill(
        'Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.getCapabilities:()I'
    );
    for (const method of ['dumpJavaBacktraceToFileTimeout', 'dumpNativeBacktraceToFileTimeout']) {
        assert.doesNotThrow(() =>
            auditApi28(
                api,
                [
                    ...prefix,
                    `Methodref #1.#2 // android/os/Debug.${method}:(ILjava/lang/String;I)Z`,
                ].join('\n')
            )
        );
        assert.throws(() =>
            auditApi28(
                api,
                [
                    ...prefix,
                    `Methodref #1.#2 // android/os/Debug.${method}:(ILjava/lang/String;)Z`,
                ].join('\n')
            )
        );
    }
    assert.throws(() =>
        auditApi28(
            api,
            [
                ...prefix,
                'Methodref #1.#2 // android/os/Debug.dumpHprofData:(Ljava/lang/String;)V',
            ].join('\n')
        )
    );
    assert.throws(
        () =>
            auditApi28(
                api,
                [
                    ...prefix,
                    'Methodref #1.#2 // java/lang/reflect/Method.invoke:(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;',
                ].join('\n')
            ),
        /forbidden helper/
    );
});

test('snapshot rejects stale scalars, detached targets and changed child topology', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-snapshot-contract-'));
    try {
        const root = fileURLToPath(project);
        const source = join(root, 'observation');
        const declarations = join(temp, 'declarations');
        const compiled = join(temp, 'production');
        const boundary = join(temp, 'boundary');
        for (const directory of [declarations, compiled, boundary]) mkdirSync(directory);
        const android = join(sdk, 'platforms/android-34/android.jar');
        const separator = process.platform === 'win32' ? ';' : ':';
        const tool = (name: string) =>
            join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        const common = ['--release', '8', '-g:none', '-encoding', 'UTF-8'];
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                android,
                '-d',
                declarations,
                join(source, 'stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java'),
                join(source, 'stubs/android/os/Debug.java'),
                join(source, 'stubs/android/view/accessibility/AccessibilityInteractionClient.java'),
                join(source, 'stubs/android/app/ActivityThread.java'),
                join(source, 'stubs/android/content/pm/IPackageManager.java'),
                join(source, 'stubs/android/content/pm/ParceledListSlice.java'),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                [declarations, android].join(separator),
                '-d',
                compiled,
                ...['Main', 'Xml', 'WindowMetadata', 'PackageInventory'].map((name) =>
                    join(source, 'src/ru/voboost/installer/observation', name + '.java')
                ),
            ],
            { timeout: 60000 }
        );
        const fixtures = [
            'NodeFixture.java',
            'PreflightFixture.java',
            'CleanupFixture.java',
            'android/view/accessibility/AccessibilityWindowInfo.java',
            'VendorFixture.java',
            'android/util/Base64.java',
            'android/os/SystemClock.java',
            'android/graphics/Rect.java',
            'android/view/accessibility/AccessibilityNodeInfo.java',
            'android/view/accessibility/AccessibilityInteractionClient.java',
        ];
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                [compiled, declarations, android].join(separator),
                '-d',
                boundary,
                ...fixtures.map((name) => join(source, 'tests/snapshot', name)),
            ],
            { timeout: 60000 }
        );
        const output = execFileSync(
            tool('java'),
            [
                '-classpath',
                [boundary, compiled, declarations, android].join(separator),
                'NodeFixture',
            ],
            { encoding: 'utf8', timeout: 10000 }
        );
        assert.equal(
            output.trim(),
            '14 actual Main vendorAgree scenarios passed\n11 actual preflight coordinator scenarios passed\n11 actual capture-cleanup fault scenarios passed\n36 actual production-method scenarios passed'
        );
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('ANR signal capture rejects stale traces, wrong identities and file races', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-anr-signal-contract-'));
    try {
        const root = fileURLToPath(project);
        const source = join(root, 'observation');
        const declarations = join(temp, 'declarations');
        const compiled = join(temp, 'production');
        const boundary = join(temp, 'boundary');
        for (const directory of [declarations, compiled, boundary]) mkdirSync(directory);
        const android = join(sdk, 'platforms/android-34/android.jar');
        const separator = process.platform === 'win32' ? ';' : ':';
        const tool = (name: string) =>
            join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        const common = ['--release', '8', '-g:none', '-encoding', 'UTF-8'];
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                android,
                '-d',
                declarations,
                join(source, 'stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java'),
                join(source, 'stubs/android/os/Debug.java'),
                join(source, 'stubs/android/view/accessibility/AccessibilityInteractionClient.java'),
                join(source, 'stubs/android/app/ActivityThread.java'),
                join(source, 'stubs/android/content/pm/IPackageManager.java'),
                join(source, 'stubs/android/content/pm/ParceledListSlice.java'),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                [declarations, android].join(separator),
                '-d',
                compiled,
                ...['Main', 'Xml', 'WindowMetadata', 'PackageInventory'].map((name) =>
                    join(source, 'src/ru/voboost/installer/observation', name + '.java')
                ),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-d',
                boundary,
                join(source, 'tests/anr/AnrContract.java'),
                join(source, 'tests/anr/android/system/StructStat.java'),
            ],
            { timeout: 60000 }
        );
        const output = execFileSync(
            tool('java'),
            [
                '-classpath',
                [boundary, compiled, declarations, android].join(separator),
                'AnrContract',
            ],
            { encoding: 'utf8', timeout: 10000 }
        );
        assert.equal(output.trim(), '43 actual staged Main predicate checks passed');
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('Paired ANR capture rejects target identity changes PID reuse and reboot', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-anr-signal-contract-'));
    try {
        const root = fileURLToPath(project);
        const source = join(root, 'observation');
        const declarations = join(temp, 'declarations');
        const compiled = join(temp, 'production');
        const boundary = join(temp, 'boundary');
        for (const directory of [declarations, compiled, boundary]) mkdirSync(directory);
        const android = join(sdk, 'platforms/android-34/android.jar');
        const separator = process.platform === 'win32' ? ';' : ':';
        const tool = (name: string) =>
            join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        const common = ['--release', '8', '-g:none', '-encoding', 'UTF-8'];
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                android,
                '-d',
                declarations,
                join(source, 'stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java'),
                join(source, 'stubs/android/os/Debug.java'),
                join(source, 'stubs/android/view/accessibility/AccessibilityInteractionClient.java'),
                join(source, 'stubs/android/app/ActivityThread.java'),
                join(source, 'stubs/android/content/pm/IPackageManager.java'),
                join(source, 'stubs/android/content/pm/ParceledListSlice.java'),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                [declarations, android].join(separator),
                '-d',
                compiled,
                ...['Main', 'Xml', 'WindowMetadata', 'PackageInventory'].map((name) =>
                    join(source, 'src/ru/voboost/installer/observation', name + '.java')
                ),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-d',
                boundary,
                join(source, 'tests/anr/PairedAnrContract.java'),
                join(source, 'tests/anr/android/system/StructStat.java'),
            ],
            { timeout: 60000 }
        );
        const output = execFileSync(
            tool('java'),
            [
                '-classpath',
                [boundary, compiled, declarations, android].join(separator),
                'PairedAnrContract',
            ],
            { encoding: 'utf8', timeout: 10000 }
        );
        assert.equal(output.trim(), '24 paired target identity checks passed');
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});

test('historical ANR archival reader enforces ownership, races and byte ceilings', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-anr-signal-contract-'));
    try {
        const root = fileURLToPath(project);
        const source = join(root, 'observation');
        const declarations = join(temp, 'declarations');
        const compiled = join(temp, 'production');
        const boundary = join(temp, 'boundary');
        for (const directory of [declarations, compiled, boundary]) mkdirSync(directory);
        const android = join(sdk, 'platforms/android-34/android.jar');
        const separator = process.platform === 'win32' ? ';' : ':';
        const tool = (name: string) =>
            join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        const common = ['--release', '8', '-g:none', '-encoding', 'UTF-8'];
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                android,
                '-d',
                declarations,
                join(source, 'stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java'),
                join(source, 'stubs/android/os/Debug.java'),
                join(source, 'stubs/android/view/accessibility/AccessibilityInteractionClient.java'),
                join(source, 'stubs/android/app/ActivityThread.java'),
                join(source, 'stubs/android/content/pm/IPackageManager.java'),
                join(source, 'stubs/android/content/pm/ParceledListSlice.java'),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-classpath',
                [declarations, android].join(separator),
                '-d',
                compiled,
                ...['Main', 'Xml', 'WindowMetadata', 'PackageInventory'].map((name) =>
                    join(source, 'src/ru/voboost/installer/observation', name + '.java')
                ),
            ],
            { timeout: 60000 }
        );
        execFileSync(
            tool('javac'),
            [
                ...common,
                '-d',
                boundary,
                join(source, 'tests/anr/archive/ArchiveContract.java'),
                join(source, 'tests/anr/android/system/StructStat.java'),
                join(source, 'tests/anr/archive/Os.java'),
                join(source, 'tests/anr/archive/OsConstants.java'),
                join(source, 'tests/anr/archive/SystemClock.java'),
            ],
            { timeout: 60000 }
        );
        const output = execFileSync(
            tool('java'),
            [
                '-classpath',
                [boundary, compiled, declarations, android].join(separator),
                'ArchiveContract',
                join(temp, 'archive.fixture'),
            ],
            { encoding: 'utf8', timeout: 10000 }
        );
        assert.match(output.trim(), /^34 actual archive reader and selection checks passed$/);
    } finally {
        rmSync(temp, { recursive: true, force: true });
    }
});


test('fixture Binder API approval is descriptor-exact and retains reflection rejection', () => {
    const api = readFileSync(join(sdk, 'platforms/android-34/data/api-versions.xml'), 'utf8');
    const prefix = Array(30).fill('Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.getCapabilities:()I');
    const approved = [
        'android/app/ActivityThread.getPackageManager:()Landroid/content/pm/IPackageManager;',
        'android/content/pm/IPackageManager.getApplicationInfo:(Ljava/lang/String;II)Landroid/content/pm/ApplicationInfo;',
        'android/content/pm/IPackageManager.getInstalledPackages:(II)Landroid/content/pm/ParceledListSlice;',
        'android/content/pm/ParceledListSlice.getList:()Ljava/util/List;',
    ];
    for (const descriptor of approved) {
        assert.doesNotThrow(() => auditApi28(api, [...prefix, 'Methodref #1.#2 // ' + descriptor].join('\n')));
        assert.throws(() => auditApi28(api, [...prefix, 'Methodref #1.#2 // ' + descriptor.replace(':(', ':(I')].join('\n')));
    }
    for (const forbidden of [
        'android/app/ActivityThread.systemMain:()Landroid/app/ActivityThread;',
        'android/content/pm/IPackageManager.getPackageInfo:(Ljava/lang/String;II)Landroid/content/pm/PackageInfo;',
        'java/lang/reflect/Method.invoke:(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;',
    ]) assert.throws(() => auditApi28(api, [...prefix, 'Methodref #1.#2 // ' + forbidden].join('\n')));
});

test('API30 window read audit admits only fixed display APIs', () => {
    const api = readFileSync(join(sdk, 'platforms/android-34/data/api-versions.xml'), 'utf8');
    const prefix = Array(30).fill('Methodref #1.#2 // android/accessibilityservice/AccessibilityServiceInfo.getCapabilities:()I');
    for (const descriptor of [
        'android/app/UiAutomation.getWindowsOnAllDisplays:()Landroid/util/SparseArray;',
        'android/util/SparseArray.get:(I)Ljava/lang/Object;',
    ]) {
        assert.doesNotThrow(() => auditApi28(api, [...prefix, 'Methodref #1.#2 // ' + descriptor].join('\n')));
        assert.throws(() => auditApi28(api, [...prefix, 'Methodref #1.#2 // ' + descriptor.replace(':(', ':(I')].join('\n')));
    }
});

test('fixed fixture Binder classification distinguishes absence, failures and platform flags', () => {
    const temp = mkdtempSync(join(tmpdir(), 'voboost-fixture-classification-'));
    try {
        const source = join(fileURLToPath(project), 'observation');
        const declarations = join(temp, 'declarations'), compiled = join(temp, 'production'), boundary = join(temp, 'boundary');
        for (const path of [declarations, compiled, boundary]) mkdirSync(path);
        const android = join(sdk, 'platforms/android-34/android.jar');
        const separator = process.platform === 'win32' ? ';' : ':';
        const tool = (name: string) => join(jdk, 'bin', name + (process.platform === 'win32' ? '.exe' : ''));
        const compile = (output: string, classpath: string[], files: string[]) => execFileSync(tool('javac'),
            ['--release', '8', '-g:none', '-encoding', 'UTF-8', '-classpath', classpath.join(separator), '-d', output, ...files], { timeout: 60000 });
        compile(declarations, [android], [
            'com/android/uiautomator/core/UiAutomationShellWrapper', 'android/os/Debug',
            'android/view/accessibility/AccessibilityInteractionClient', 'android/app/ActivityThread',
            'android/content/pm/IPackageManager', 'android/content/pm/ParceledListSlice',
        ].map((name) => join(source, 'stubs', name + '.java')));
        compile(compiled, [declarations, android], ['Main', 'Xml', 'WindowMetadata', 'PackageInventory'].map((name) =>
            join(source, 'src/ru/voboost/installer/observation', name + '.java')));
        compile(boundary, [compiled, declarations, android], [
            ...['FixtureClassificationTest', 'android/app/ActivityThread', 'android/content/pm/ApplicationInfo',
                'android/content/pm/PackageItemInfo', 'android/util/SparseArray'].map((name) => join(source, 'tests/fixture', name + '.java')),
            join(source, 'tests/snapshot/android/os/SystemClock.java'),
        ]);
        const result = execFileSync(tool('java'), ['-cp', [boundary, compiled, declarations, android].join(separator),
            'FixtureClassificationTest'], { timeout: 10000, encoding: 'utf8' });
        assert.match(result, /production behavior PASS/);
    } finally { rmSync(temp, { recursive: true, force: true }); }
});
