// Dependency-free guard for packaging matching MX/backend/frontend releases.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';

const read=path=>readFile(new URL(path,import.meta.url),'utf8');
const cargo=await read('../../Cargo.toml');
const packageBlock=cargo.match(/^\[package\]\s*\n([\s\S]*?)(?=^\[|$(?![\s\S]))/m)?.[1];
const version=packageBlock?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
assert.ok(version,'Cargo package version is missing');
assert.equal(packageBlock?.match(/^name\s*=\s*"([^"]+)"/m)?.[1],'litiaina-mx-origin','Backend product must be MX Origin');
const frontend=JSON.parse(await read('../package.json'));
const lock=JSON.parse(await read('../package-lock.json'));
const cargoLock=await read('../../Cargo.lock');
const backendLock=cargoLock.split('[[package]]').find(block=>/^name\s*=\s*"litiaina-mx-origin"\s*$/m.test(block));
assert.equal(frontend.version,version,'Frontend/backend versions must match');
assert.equal(lock.version,version,'Frontend lockfile version must match');
assert.equal(lock.packages[''].version,version,'Frontend lockfile root version must match');
assert.equal(backendLock?.match(/^version\s*=\s*"([^"]+)"/m)?.[1],version,'Cargo lockfile root version must match');
const readme=await read('../../README.md');
assert.equal(frontend.name,'litiaina-mx-origin-frontend','Frontend product must be MX Origin');
assert.ok(readme.includes(`**Development target: ${version}.**`),'README development target must match the package');
assert.ok(readme.includes('unreleased and not production-qualified'),'Development status must be explicit');
console.log(`MX Origin development metadata verified: ${version} (unreleased; no release approval implied).`);
