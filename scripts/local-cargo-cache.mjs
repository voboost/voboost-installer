import fs from 'node:fs';
import path from 'node:path';

// Opt-in local dependency cache. Never use repository or disposable output paths.
export function validateCache(directory, forbidden) {
    if (!path.isAbsolute(directory) || path.resolve(directory) !== directory || directory === '/') {
        throw new Error('Cargo cache must be a normalized absolute directory');
    }
    const overlaps = (a, b) => a === b || a.startsWith(`${b}/`) || b.startsWith(`${a}/`);
    for (const value of forbidden) {
        let ancestor = path.resolve(value);
        const missing = [];
        const exists = (candidate) => {
            try { fs.lstatSync(candidate); return true; }
            catch (error) { if (error.code === 'ENOENT') return false; throw error; }
        };
        while (!exists(ancestor)) {
            const parent = path.dirname(ancestor);
            if (parent === ancestor) throw new Error('Cannot resolve output ancestor');
            missing.unshift(path.basename(ancestor));
            ancestor = parent;
        }
        const canonical = path.join(fs.realpathSync(ancestor), ...missing);
        if (overlaps(directory, path.resolve(value)) || overlaps(directory, canonical)) {
            throw new Error('Cargo cache overlaps repository or output');
        }
    }
    let current = directory;
    while (true) {
        const stat = fs.lstatSync(current);
        if (!stat.isDirectory() || stat.isSymbolicLink() || (stat.mode & 0o022) || (stat.uid !== process.getuid() && stat.uid !== 0)) {
            throw new Error('Cargo cache ancestry must be non-symlink directories owned by this user or root without group/world write');
        }
        if (current === directory && (stat.uid !== process.getuid() || (stat.mode & 0o022))) {
            throw new Error('Cargo cache must be owned by this user and not writable by others');
        }
        const parent = path.dirname(current);
        if (parent === current) break;
        current = parent;
    }
    return directory;
}

if (process.argv[1] === import.meta.filename) {
    try {
        process.stdout.write(validateCache(process.argv[2], process.argv.slice(3)));
    } catch (error) {
        console.error(error.message);
        process.exitCode = 2;
    }
}
