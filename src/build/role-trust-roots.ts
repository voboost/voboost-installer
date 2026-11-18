import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { runProcess, type ProcessRunner } from './lib-process.ts';

const MAX_PUBLIC_KEY_BYTES = 4096;
const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

export const ROLE_TRUST_ROOTS = [
    {
        role: 'release-catalog',
        pathEnvironment: 'RELEASE_CATALOG_PUBLIC_KEY',
        publicDerEnvironment: 'VOBOOST_RELEASE_CATALOG_PUBLIC_KEY_SPKI_BASE64',
        signaturePathEnvironment: 'RELEASE_CATALOG_ROLE_FIXTURE_SIGNATURE',
        signatureEnvironment: 'VOBOOST_RELEASE_CATALOG_ROLE_FIXTURE_SIGNATURE_BASE64',
        publicFileName: 'release-catalog-public.pem',
        signatureFileName: 'release-catalog-role-fixture.sig',
        document: Buffer.from('voboost-role-trust-fixture-v1:release-catalog\n'),
    },
    {
        role: 'restore',
        pathEnvironment: 'RESTORE_PUBLIC_KEY',
        publicDerEnvironment: 'VOBOOST_RESTORE_PUBLIC_KEY_SPKI_BASE64',
        signaturePathEnvironment: 'RESTORE_ROLE_FIXTURE_SIGNATURE',
        signatureEnvironment: 'VOBOOST_RESTORE_ROLE_FIXTURE_SIGNATURE_BASE64',
        publicFileName: 'restore-public.pem',
        signatureFileName: 'restore-role-fixture.sig',
        document: Buffer.from('voboost-role-trust-fixture-v1:restore\n'),
    },
    {
        role: 'native-executable',
        pathEnvironment: 'NATIVE_EXECUTABLE_PUBLIC_KEY',
        publicDerEnvironment: 'VOBOOST_NATIVE_EXECUTABLE_PUBLIC_KEY_SPKI_BASE64',
        signaturePathEnvironment: 'NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE',
        signatureEnvironment: 'VOBOOST_NATIVE_EXECUTABLE_ROLE_FIXTURE_SIGNATURE_BASE64',
        publicFileName: 'native-executable-public.pem',
        signatureFileName: 'native-executable-role-fixture.sig',
        document: Buffer.from('voboost-role-trust-fixture-v1:native-executable\n'),
    },
] as const;

interface OpenedBytes {
    bytes: Buffer;
    path: string;
}

export interface ValidatedRoleTrustRoot {
    role: (typeof ROLE_TRUST_ROOTS)[number]['role'];
    publicKeyPath: string;
    signaturePath: string;
    publicKey: crypto.KeyObject;
    identity: Buffer;
}

export interface RoleTrustProvision {
    roots: ValidatedRoleTrustRoot[];
    buildEnvironment: NodeJS.ProcessEnv;
    fixtureSignaturePaths: string[];
}

function requireAbsolutePath(environment: NodeJS.ProcessEnv, variable: string): string {
    const value = environment[variable];
    if (!value) {
        throw new Error(`Missing required role trust input: ${variable}`);
    }
    if (!path.isAbsolute(value)) {
        throw new Error(`${variable} must name an absolute path`);
    }
    return value;
}

function stableMetadata(before: fs.Stats, after: fs.Stats): boolean {
    return (
        before.dev === after.dev &&
        before.ino === after.ino &&
        before.size === after.size &&
        before.mtimeMs === after.mtimeMs &&
        before.ctimeMs === after.ctimeMs
    );
}

function readExactRegularFile(filePath: string, maximumBytes: number, label: string): OpenedBytes {
    const pathStats = fs.lstatSync(filePath, { throwIfNoEntry: false });
    if (!pathStats?.isFile() || pathStats.isSymbolicLink()) {
        throw new Error(`${label} must be a non-symlink regular file: ${filePath}`);
    }
    const noFollow = fs.constants.O_NOFOLLOW ?? 0;
    const descriptor = fs.openSync(filePath, fs.constants.O_RDONLY | noFollow);
    try {
        const before = fs.fstatSync(descriptor);
        if (!before.isFile() || before.size <= 0 || before.size > maximumBytes) {
            throw new Error(`${label} must contain 1..=${maximumBytes} bytes: ${filePath}`);
        }
        if (!stableMetadata(pathStats, before)) {
            throw new Error(`${label} path changed while being opened: ${filePath}`);
        }
        const bytes = Buffer.alloc(before.size);
        let offset = 0;
        while (offset < bytes.length) {
            const count = fs.readSync(descriptor, bytes, offset, bytes.length - offset, offset);
            if (count === 0) {
                throw new Error(`${label} changed while being read: ${filePath}`);
            }
            offset += count;
        }
        const extra = Buffer.alloc(1);
        if (fs.readSync(descriptor, extra, 0, 1, offset) !== 0) {
            throw new Error(`${label} exceeded its declared bound while being read: ${filePath}`);
        }
        const after = fs.fstatSync(descriptor);
        if (!stableMetadata(before, after)) {
            throw new Error(`${label} identity or metadata changed while being read: ${filePath}`);
        }
        return { bytes, path: filePath };
    } finally {
        fs.closeSync(descriptor);
    }
}

function parseEd25519PublicKey(
    bytes: Buffer,
    label: string
): {
    key: crypto.KeyObject;
    identity: Buffer;
} {
    let key: crypto.KeyObject;
    try {
        key = crypto.createPublicKey(bytes);
    } catch (error) {
        throw new Error(`${label} must be a valid public-key SPKI`, { cause: error });
    }
    if (key.type !== 'public' || key.asymmetricKeyType !== 'ed25519') {
        throw new Error(`${label} SPKI algorithm must be Ed25519`);
    }
    const der = key.export({ format: 'der', type: 'spki' });
    if (
        der.length !== ED25519_SPKI_PREFIX.length + 32 ||
        !der.subarray(0, ED25519_SPKI_PREFIX.length).equals(ED25519_SPKI_PREFIX)
    ) {
        throw new Error(`${label} must use canonical Ed25519 SPKI encoding`);
    }
    return { key, identity: der.subarray(ED25519_SPKI_PREFIX.length) };
}

export function validateRoleTrustProvision(
    environment: NodeJS.ProcessEnv = process.env
): RoleTrustProvision {
    const parsedInputs = ROLE_TRUST_ROOTS.map((definition) => {
        const publicKeyPath = requireAbsolutePath(environment, definition.pathEnvironment);
        const signaturePath = requireAbsolutePath(environment, definition.signaturePathEnvironment);
        const publicBytes = readExactRegularFile(
            publicKeyPath,
            MAX_PUBLIC_KEY_BYTES,
            `${definition.role} public key`
        ).bytes;
        const signature = readExactRegularFile(
            signaturePath,
            64,
            `${definition.role} fixture signature`
        ).bytes;
        if (signature.length !== 64) {
            throw new Error(`${definition.role} fixture signature must contain exactly 64 bytes`);
        }
        const parsed = parseEd25519PublicKey(publicBytes, `${definition.role} public key`);
        return {
            root: {
                role: definition.role,
                publicKeyPath,
                signaturePath,
                publicKey: parsed.key,
                identity: parsed.identity,
            },
            signature,
        };
    });
    const roots = parsedInputs.map((input) => input.root);

    for (let left = 0; left < roots.length; left += 1) {
        for (let right = left + 1; right < roots.length; right += 1) {
            if (roots[left].identity.equals(roots[right].identity)) {
                throw new Error(
                    `${roots[left].role} and ${roots[right].role} public keys must be distinct`
                );
            }
        }
    }
    for (let keyIndex = 0; keyIndex < roots.length; keyIndex += 1) {
        for (let fixtureIndex = 0; fixtureIndex < roots.length; fixtureIndex += 1) {
            if (keyIndex === fixtureIndex) continue;
            if (
                crypto.verify(
                    null,
                    ROLE_TRUST_ROOTS[fixtureIndex].document,
                    roots[keyIndex].publicKey,
                    parsedInputs[fixtureIndex].signature
                )
            ) {
                throw new Error(
                    `${roots[keyIndex].role} public key accepted the ${roots[fixtureIndex].role} fixture`
                );
            }
        }
    }
    for (let index = 0; index < roots.length; index += 1) {
        if (
            !crypto.verify(
                null,
                ROLE_TRUST_ROOTS[index].document,
                roots[index].publicKey,
                parsedInputs[index].signature
            )
        ) {
            throw new Error(`${roots[index].role} fixture signature does not match its public key`);
        }
    }

    const buildEnvironment = { ...environment };
    for (const root of roots) {
        const definition = ROLE_TRUST_ROOTS.find((candidate) => candidate.role === root.role);
        if (!definition) throw new Error(`Unknown role: ${root.role}`);
        buildEnvironment[definition.pathEnvironment] = root.publicKeyPath;
        buildEnvironment[definition.signaturePathEnvironment] = root.signaturePath;
    }
    return {
        roots,
        buildEnvironment,
        fixtureSignaturePaths: roots.map((root) => root.signaturePath),
    };
}

function decodeExactBase64(value: string | undefined, variable: string): Buffer {
    if (!value || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value)) {
        throw new Error(`Missing or malformed required base64 input: ${variable}`);
    }
    const bytes = Buffer.from(value, 'base64');
    if (bytes.toString('base64') !== value) {
        throw new Error(`Non-canonical base64 input: ${variable}`);
    }
    return bytes;
}

export function materializeCiRoleTrustProvision(
    directory: string,
    githubEnvironmentPath: string,
    environment: NodeJS.ProcessEnv = process.env
): RoleTrustProvision {
    if (!path.isAbsolute(directory) || !path.isAbsolute(githubEnvironmentPath)) {
        throw new Error('CI role trust output and GITHUB_ENV paths must be absolute');
    }
    fs.mkdirSync(directory, { recursive: false, mode: 0o700 });
    const provisionEnvironment = { ...environment };
    const environmentLines: string[] = [];
    for (const definition of ROLE_TRUST_ROOTS) {
        const der = decodeExactBase64(
            environment[definition.publicDerEnvironment],
            definition.publicDerEnvironment
        );
        const parsed = parseEd25519PublicKey(
            Buffer.concat([
                Buffer.from('-----BEGIN PUBLIC KEY-----\n'),
                Buffer.from(
                    `${der
                        .toString('base64')
                        .match(/.{1,64}/g)
                        ?.join('\n')}\n`
                ),
                Buffer.from('-----END PUBLIC KEY-----\n'),
            ]),
            definition.role
        );
        const canonicalDer = parsed.key.export({ format: 'der', type: 'spki' });
        if (!canonicalDer.equals(der)) {
            throw new Error(
                `${definition.publicDerEnvironment} must be canonical Ed25519 SPKI DER`
            );
        }
        const signature = decodeExactBase64(
            environment[definition.signatureEnvironment],
            definition.signatureEnvironment
        );
        if (signature.length !== 64) {
            throw new Error(`${definition.signatureEnvironment} must decode to exactly 64 bytes`);
        }
        const publicKeyPath = path.join(directory, definition.publicFileName);
        const signaturePath = path.join(directory, definition.signatureFileName);
        fs.writeFileSync(publicKeyPath, parsed.key.export({ format: 'pem', type: 'spki' }), {
            flag: 'wx',
            mode: 0o600,
        });
        fs.writeFileSync(signaturePath, signature, { flag: 'wx', mode: 0o600 });
        provisionEnvironment[definition.pathEnvironment] = publicKeyPath;
        provisionEnvironment[definition.signaturePathEnvironment] = signaturePath;
        environmentLines.push(`${definition.pathEnvironment}=${publicKeyPath}`);
        environmentLines.push(`${definition.signaturePathEnvironment}=${signaturePath}`);
    }
    fs.appendFileSync(githubEnvironmentPath, `${environmentLines.join('\n')}\n`, {
        encoding: 'utf8',
        flag: 'a',
    });
    return validateRoleTrustProvision(provisionEnvironment);
}

export function materializeTestRoleTrustProvision(
    directory: string,
    environmentPath: string,
    environment: NodeJS.ProcessEnv = process.env
): RoleTrustProvision {
    if (!path.isAbsolute(directory) || !path.isAbsolute(environmentPath)) {
        throw new Error('Test role trust output and environment paths must be absolute');
    }
    fs.mkdirSync(directory, { recursive: false, mode: 0o700 });
    const provisionEnvironment = { ...environment };
    const environmentLines: string[] = ['VOBOOST_TEST_ROLE_ROOTS=1'];
    provisionEnvironment.VOBOOST_TEST_ROLE_ROOTS = '1';
    for (const definition of ROLE_TRUST_ROOTS) {
        const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
        const signature = crypto.sign(null, definition.document, privateKey);
        const publicKeyPath = path.join(directory, definition.publicFileName);
        const signaturePath = path.join(directory, definition.signatureFileName);
        fs.writeFileSync(publicKeyPath, publicKey.export({ format: 'pem', type: 'spki' }), {
            flag: 'wx',
            mode: 0o600,
        });
        fs.writeFileSync(signaturePath, signature, { flag: 'wx', mode: 0o600 });
        provisionEnvironment[definition.pathEnvironment] = publicKeyPath;
        provisionEnvironment[definition.signaturePathEnvironment] = signaturePath;
        environmentLines.push(`${definition.pathEnvironment}=${publicKeyPath}`);
        environmentLines.push(`${definition.signaturePathEnvironment}=${signaturePath}`);
    }
    fs.writeFileSync(environmentPath, `${environmentLines.join('\n')}\n`, {
        encoding: 'utf8',
        flag: 'wx',
        mode: 0o600,
    });
    return validateRoleTrustProvision(provisionEnvironment);
}

export function verifyPackagedRoleTrustRoots(
    executablePath: string,
    provision: RoleTrustProvision = validateRoleTrustProvision(),
    runCommand: ProcessRunner = runProcess
): void {
    if (!path.isAbsolute(executablePath)) {
        throw new Error('Packaged executable path must be absolute');
    }
    runCommand(executablePath, [
        '--verify-embedded-role-roots',
        ...provision.roots.map((root) => root.signaturePath),
    ]);
}

function main(arguments_: readonly string[]): void {
    const [command, firstArgument, secondArgument] = arguments_;
    switch (command) {
        case 'materialize-ci':
            if (!firstArgument || !secondArgument) {
                throw new Error(
                    'Usage: role-trust-roots.ts materialize-ci <absolute-directory> <absolute-github-env>'
                );
            }
            materializeCiRoleTrustProvision(firstArgument, secondArgument);
            return;
        case 'validate':
            validateRoleTrustProvision();
            return;
        case 'materialize-test':
            if (!firstArgument || !secondArgument) {
                throw new Error(
                    'Usage: role-trust-roots.ts materialize-test <absolute-directory> <absolute-environment-file>'
                );
            }
            materializeTestRoleTrustProvision(firstArgument, secondArgument);
            return;
        case 'verify-output':
            if (!firstArgument) {
                throw new Error('Usage: role-trust-roots.ts verify-output <absolute-executable>');
            }
            verifyPackagedRoleTrustRoots(path.resolve(firstArgument));
            return;
        default:
            throw new Error(
                'Usage: role-trust-roots.ts <materialize-ci|materialize-test|validate|verify-output> ...'
            );
    }
}

function isMainModule(): boolean {
    return (
        process.argv[1] !== undefined &&
        fileURLToPath(import.meta.url) === path.resolve(process.argv[1])
    );
}

if (isMainModule()) {
    main(process.argv.slice(2));
}
