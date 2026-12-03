import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { signRelease, verifyRelease } from './sign_update.mjs';

test('release pipeline binds every field and file to the publisher', () => {
  mkdirSync('data', { recursive: true });
  const testRoot = realpathSync('data');
  const dir = mkdtempSync(join(testRoot, 'signed-update-'));
  try {
    const { publicKey, privateKey } = generateKeyPairSync('ed25519');
    const id = Buffer.from('testkey1');
    const rawPublic = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32);
    const packet = Buffer.concat([Buffer.from('Ed'), id, rawPublic]);
    const config = { identifier: 'com.turingmirror.gpt-sovits-fabric', plugins: { updater: {
      pubkey: Buffer.from('untrusted comment: test\n' + packet.toString('base64') + '\n').toString('base64'),
    } } };
    const signer = (file) => {
      const bytes = readFileSync(file);
      const signature = sign(null, createHash('blake2b512').update(bytes).digest(), privateKey);
      const packet = Buffer.concat([Buffer.from('ED'), id, signature]);
      const comment = Buffer.from('test');
      return Buffer.from('untrusted comment: test\n' + packet.toString('base64') + '\ntrusted comment: test\n' +
        sign(null, Buffer.concat([signature, comment]), privateKey).toString('base64') + '\n').toString('base64');
    };
    const file = join(dir, 'patch.zip'); writeFileSync(file, 'signed-test-patch');
    const entry = signRelease(file, '2.0.0', 'gui_patch', '1.0.0', config, signer);
    verifyRelease(file, entry, config);
    for (const field of ['version', 'package_type', 'sha256', 'min_app_version', 'signature', 'manifest_signature']) {
      assert.throws(() => verifyRelease(file, { ...entry, [field]: 'changed' }, config), field);
    }
    const body = JSON.parse(entry.signed_manifest); body.product = 'another.product';
    assert.throws(() => verifyRelease(file, { ...entry, signed_manifest: JSON.stringify(body) }, config));
    writeFileSync(file, 'tampered-patch');
    assert.throws(() => verifyRelease(file, entry, config));
  } finally {
    assert.equal(dirname(realpathSync(dir)), testRoot);
    rmSync(dir, { recursive: true, force: true });
  }
});
