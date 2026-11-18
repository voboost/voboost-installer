import { strict as assert } from 'node:assert';
import { test } from 'node:test';
import { acquireObservationSdk, extractCompilerInput } from '../src/build/observation-sdk.ts';

function zip(name: string, kind = 0x81a40000): Buffer {
    const filename = Buffer.from(name);
    const payload = Buffer.from('compiler input fixture');
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50);
    local.writeUInt32LE(payload.length, 18);
    local.writeUInt32LE(payload.length, 22);
    local.writeUInt16LE(filename.length, 26);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50);
    central.writeUInt32LE(payload.length, 20);
    central.writeUInt32LE(payload.length, 24);
    central.writeUInt16LE(filename.length, 28);
    central.writeUInt32LE(kind >>> 0, 38);
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50);
    end.writeUInt16LE(1, 8);
    end.writeUInt16LE(1, 10);
    end.writeUInt32LE(46 + filename.length, 12);
    end.writeUInt32LE(30 + filename.length + payload.length, 16);
    return Buffer.concat([local, filename, payload, central, filename, end]);
}

test('SDK ZIP extraction reads only one fixed regular compiler entry and rejects unsafe metadata', () => {
    assert.equal(
        extractCompilerInput(zip('android-34/android.jar'), '/android.jar').toString(),
        'compiler input fixture'
    );
    for (const name of [
        '../android.jar',
        '/android.jar',
        'unsafe/nested/android.jar',
        'C:/android.jar',
    ])
        assert.throws(() => extractCompilerInput(zip(name), '/android.jar'));
    assert.throws(() =>
        extractCompilerInput(zip('android-34/android.jar', 0xa1ff0000), '/android.jar')
    );
    assert.throws(() =>
        extractCompilerInput(zip('android-34/android.jar', 0x41ff0000), '/android.jar')
    );
    assert.throws(() => extractCompilerInput(zip('android-34/other.jar'), '/android.jar'));
    assert.throws(() => extractCompilerInput(Buffer.alloc(4), '/android.jar'));
});

test('CI acquisition refuses outputs outside the installer build tree before networking', async () => {
    await assert.rejects(
        acquireObservationSdk('/private/tmp/voboost-sdk-acquisition-denied'),
        /below the installer build/
    );
});
