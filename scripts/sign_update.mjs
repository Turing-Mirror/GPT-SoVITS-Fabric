// Sign both the exact payload and product/version/type/hash/minimum-version metadata.
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { spawnSync } from 'node:child_process';
import { verifySignature } from './verify_setup_signature.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CONFIG = resolve(ROOT, 'app/src-tauri/tauri.conf.json');
const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');
const versionPattern = /^\d+\.\d+\.\d+(?:(?:-hotfix|-part)\d+)?$/;

export function manifestFor(bytes, version, packageType, minVersion, product) {
  if (!versionPattern.test(version) || !versionPattern.test(minVersion) ||
      !['gui_patch', 'full_package'].includes(packageType)) throw new Error('Invalid release metadata');
  return { product, version, package_type: packageType, sha256: sha256(bytes), min_app_version: minVersion };
}

export function verifyRelease(file, entry, config) {
  const bytes = readFileSync(file);
  verifySignature(bytes, config.plugins.updater.pubkey, entry.signature);
  verifySignature(Buffer.from(entry.signed_manifest, 'utf8'), config.plugins.updater.pubkey, entry.manifest_signature);
  const manifest = JSON.parse(entry.signed_manifest);
  const expected = manifestFor(bytes, entry.version, entry.package_type, entry.min_app_version, config.identifier);
  if (JSON.stringify(manifest) !== JSON.stringify(expected) || entry.sha256 !== expected.sha256) {
    throw new Error('Release metadata does not match the signed product, version, type, minimum or file');
  }
  return entry;
}

function signer(file) {
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY && !process.env.TAURI_SIGNING_PRIVATE_KEY_PATH) {
    throw new Error('Set the existing Tauri release signing secret');
  }
  const cli = resolve(ROOT, 'app/node_modules/@tauri-apps/cli/tauri.js');
  const result = spawnSync(process.execPath, [cli, 'signer', 'sign', file], { cwd: ROOT, stdio: 'inherit' });
  if (result.status !== 0) throw new Error('Tauri signing failed');
  return readFileSync(file + '.sig', 'utf8').trim();
}

export function signRelease(file, version, packageType, minVersion, config, sign = signer) {
  const manifest = manifestFor(readFileSync(file), version, packageType, minVersion, config.identifier);
  const signature = sign(file);
  const signedManifest = JSON.stringify(manifest) + '\n';
  const manifestFile = file + '.manifest.json';
  writeFileSync(manifestFile, signedManifest);
  const manifestSignature = sign(manifestFile);
  const entry = { ...manifest, signature, signed_manifest: signedManifest, manifest_signature: manifestSignature };
  verifyRelease(file, entry, config);
  writeFileSync(file + '.release.json', JSON.stringify(entry, null, 2) + '\n');
  return entry;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [mode, input, version, packageType, minimum] = process.argv.slice(2);
    const file = resolve(input);
    const config = JSON.parse(readFileSync(CONFIG, 'utf8'));
    if (mode === '--verify') verifyRelease(file, JSON.parse(readFileSync(file + '.release.json', 'utf8')), config);
    else if (mode === '--sign') signRelease(file, version, packageType, minimum, config);
    else throw new Error('Usage: sign_update.mjs --sign FILE VERSION gui_patch|full_package MIN_VERSION; or --verify FILE');
    console.log('Publisher payload and release-manifest signatures verified.');
  } catch (error) { console.error(error.message); process.exitCode = 1; }
}
