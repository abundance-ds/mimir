import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { X509Certificate } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import {
  APPLE_RELEASE_KEYS,
  CONNECTION_RELEASE_KEYS,
  WINDOWS_RELEASE_KEYS,
  appleSigningCertificate,
  configureAppleSigning,
  loadReleaseEnv,
  loadLocalUpdaterCredentials,
  parseEnv,
  requireReleaseKeys,
  requireUpdaterKeys,
  stripPersonalSlackTokens,
  updaterBuildEnv,
  updaterSignerEnv,
  windowsSigningConfig,
} from './release-env.mjs'

test('parses dotenv and shell-export assignments with last value winning', () => {
  const values = parseEnv(`
    # comment
    export NAME="first"
    SINGLE='two'
    PLAIN=three # comment
    NAME="last"
  `)
  assert.deepEqual(Object.fromEntries(values), {
    NAME: 'last',
    SINGLE: 'two',
    PLAIN: 'three',
  })
})

test('loads legacy Apple aliases without replacing explicit environment values', () => {
  const env = {
    APPLE_PASSWORD: 'explicit',
    CSC_LINK: 'certificate',
    CSC_KEY_PASSWORD: 'certificate-password',
    APPLE_APP_SPECIFIC_PASSWORD: 'legacy-password',
  }
  loadReleaseEnv({ env, path: '/missing', allowMissing: true })
  assert.equal(env.APPLE_CERTIFICATE, 'certificate')
  assert.equal(env.APPLE_CERTIFICATE_PASSWORD, 'certificate-password')
  assert.equal(env.APPLE_PASSWORD, 'explicit')
})

test('uses the certificate common name for Tauri and rejects a different signing identity', t => {
  const dir = mkdtempSync(join(tmpdir(), 'mimir-signing-test-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const openssl = args => execFileSync('/usr/bin/openssl', args, {
    cwd: dir, stdio: ['ignore', 'pipe', 'pipe'],
  })
  openssl(['req', '-new', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
    '-subj', '/CN=Mimir test signer', '-keyout', 'key.pem', '-out', 'cert.pem'])
  const certificate = new X509Certificate(readFileSync(join(dir, 'cert.pem')))
  const bundle = openssl(['pkcs12', '-export', '-inkey', 'key.pem', '-in', 'cert.pem',
    '-passout', 'pass:test'])
  const env = { APPLE_CERTIFICATE: bundle.toString('base64'), APPLE_CERTIFICATE_PASSWORD: 'test' }
  for (const identity of ['Mimir test signer', certificate.fingerprint.replaceAll(':', '')]) {
    assert.equal(appleSigningCertificate({ ...env, APPLE_SIGNING_IDENTITY: identity }).name, 'Mimir test signer')
  }
  const fingerprint = certificate.fingerprint.replaceAll(':', '')
  const existing = { ...env, APPLE_SIGNING_IDENTITY: 'Mimir test signer' }
  configureAppleSigning(existing, `1) ${fingerprint} "Mimir test signer"`)
  assert.deepEqual(existing, { APPLE_SIGNING_IDENTITY: fingerprint })
  const fresh = { ...env, APPLE_SIGNING_IDENTITY: fingerprint }
  configureAppleSigning(fresh, '')
  assert.deepEqual(fresh, { ...env, APPLE_SIGNING_IDENTITY: 'Mimir test signer' })
  assert.throws(() => appleSigningCertificate({ ...env, APPLE_SIGNING_IDENTITY: 'unrelated' }), /does not match/)
})

test('requires only the Google client for release packaging', () => {
  assert.deepEqual(CONNECTION_RELEASE_KEYS, [
    'MIMIR_GOOGLE_OAUTH_CLIENT_ID',
    'MIMIR_GOOGLE_OAUTH_CLIENT_SECRET',
  ])
})

test('strips personal Slack tokens before Tauri runs', () => {
  const env = {
    SLACK_TOKEN: 'personal',
    SLACK_ACCESS_TOKEN: 'access',
    SLACK_USER_TOKEN: 'user',
    SLACK_BOT_TOKEN: 'bot',
    MIMIR_SLACK_TOKEN: 'mimir',
    MIMIR_GOOGLE_OAUTH_CLIENT_ID: 'google',
  }
  stripPersonalSlackTokens(env)
  assert.deepEqual(env, {
    MIMIR_GOOGLE_OAUTH_CLIENT_ID: 'google',
  })
})

test('retains a credential-safe Windows signing recipe while the platform is parked', () => {
  const env = Object.fromEntries([...APPLE_RELEASE_KEYS, ...WINDOWS_RELEASE_KEYS].map(key => [key, key]))
  requireReleaseKeys(env, APPLE_RELEASE_KEYS, 'Apple')
  const config = windowsSigningConfig(env)
  const serialized = JSON.stringify(config)
  assert.match(serialized, /artifact-signing-cli/)
  assert.match(serialized, /AZURE_CODESIGN_ENDPOINT/)
  assert.doesNotMatch(serialized, /AZURE_CLIENT_SECRET/)
  assert.doesNotMatch(serialized, /AZURE_TENANT_ID/)
})

test('updater signing accepts a secret value or a local key path and requires a password', () => {
  assert.doesNotThrow(() => requireUpdaterKeys({
    TAURI_SIGNING_PRIVATE_KEY: 'private',
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'password',
  }))
  assert.doesNotThrow(() => requireUpdaterKeys({
    TAURI_SIGNING_PRIVATE_KEY_PATH: '/private/updater.key',
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'password',
  }))
  assert.throws(
    () => requireUpdaterKeys({ TAURI_SIGNING_PRIVATE_KEY: 'private' }),
    /TAURI_SIGNING_PRIVATE_KEY_PASSWORD/,
  )
})

test('uses one updater key argument for each Tauri signing interface', () => {
  const env = {
    TAURI_SIGNING_PRIVATE_KEY_PATH: '/private/updater.key',
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'password',
  }

  loadLocalUpdaterCredentials(env)

  assert.equal(env.TAURI_SIGNING_PRIVATE_KEY, undefined)
  assert.equal(env.TAURI_SIGNING_PRIVATE_KEY_PATH, '/private/updater.key')
  assert.deepEqual(updaterBuildEnv(env), {
    TAURI_SIGNING_PRIVATE_KEY: '/private/updater.key',
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'password',
  })
  assert.deepEqual(updaterSignerEnv(env), env)
})
