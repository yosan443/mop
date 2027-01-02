import { execSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

interface PluginSpec {
  id: string;
  crateName: string;
  sourceDir: string;
  version: string;
}

const PLUGINS: PluginSpec[] = [
  {
    id: 'mop.hello',
    crateName: 'mop-plugin-hello',
    sourceDir: 'plugins/hello',
    version: '1.2.6',
  },
  {
    id: 'mop.manga',
    crateName: 'mop-plugin-manga',
    sourceDir: 'plugins/manga',
    version: '1.2.6',
  },
  {
    id: 'mop.video',
    crateName: 'mop-plugin-video',
    sourceDir: 'plugins/video',
    version: '1.2.6',
  },
  {
    id: 'mop.download',
    crateName: 'mop-plugin-download',
    sourceDir: 'plugins/download',
    version: '1.2.6',
  },
  {
    id: 'mop.torrent',
    crateName: 'mop-plugin-torrent',
    sourceDir: 'plugins/torrent',
    version: '1.2.6',
  },
];

// Third-party fixture: reuses the mop-plugin-hello binary (temp-installed direct mode)
// under a non-trusted id so the manual consent modal keeps E2E coverage.
const THIRD_PARTY_FIXTURE = {
  id: 'org.example.hello',
  crateName: 'mop-plugin-hello',
  manifestDir: 'e2e/fixtures/org.example.hello',
  version: '1.0.0',
};

export default async function globalSetup() {
  const projectRoot = path.resolve(__dirname, '..');
  const cargoTargetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(process.env.CARGO_TARGET_DIR)
    : path.join(projectRoot, 'target');
  const debugBinDir = path.join(cargoTargetDir, 'debug');
  const targetPluginsDir = process.env.MOP_E2E_PLUGINS_DIR
    ? path.resolve(process.env.MOP_E2E_PLUGINS_DIR)
    : path.resolve(projectRoot, 'target/e2e-plugins');
  const targetRunDir = path.join(os.tmpdir(), 'mop-e2e-run');
  const mediaRoot = path.join(projectRoot, 'target/e2e-media');
  fs.rmSync(mediaRoot, { recursive: true, force: true });
  fs.mkdirSync(path.join(mediaRoot, 'downloads'), { recursive: true });
  fs.mkdirSync(path.join(mediaRoot, 'torrents/output'), { recursive: true });
  fs.mkdirSync(path.join(mediaRoot, 'torrents/state'), { recursive: true });
  fs.mkdirSync(path.join(mediaRoot, 'external-download'), { recursive: true });
  fs.mkdirSync(path.join(mediaRoot, 'readonly-download'), { recursive: true });
  fs.chmodSync(path.join(mediaRoot, 'readonly-download'), 0o755);
  const backupRoot = path.join(projectRoot, 'target/e2e-backups');
  fs.rmSync(backupRoot, { recursive: true, force: true });
  fs.mkdirSync(backupRoot, { recursive: true });
  const e2eDb = path.join(projectRoot, 'target/e2e-test.db');
  const e2eConfig = [
    '[server]',
    'bind = "127.0.0.1:18999"',
    '',
    '[database]',
    `path = ${JSON.stringify(e2eDb)}`,
    '',
    '[plugins]',
    `dir = ${JSON.stringify(targetPluginsDir)}`,
    `run_dir = ${JSON.stringify(targetRunDir)}`,
    '',
    '[backup]',
    `dir = ${JSON.stringify(backupRoot)}`,
    '',
    '[resources]',
    'fake = true',
    '',
    '[limits.actions]',
    'rate_limit_per_user_per_minute = 1000',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(projectRoot, 'target/e2e-config.toml'), e2eConfig, {
    mode: 0o644,
  });

  console.log(
    '[E2E Setup] Building plugin binaries (hello, manga, video, download, torrent)...'
  );
  execSync(
    'cargo build -p mop-plugin-hello -p mop-plugin-manga -p mop-plugin-video -p mop-plugin-download -p mop-plugin-torrent',
    {
      cwd: projectRoot,
      stdio: 'inherit',
    }
  );

  console.log('[E2E Setup] Preparing plugin directories...');
  fs.rmSync(targetPluginsDir, { recursive: true, force: true });
  fs.rmSync(targetRunDir, { recursive: true, force: true });
  fs.mkdirSync(targetRunDir, { recursive: true });
  fs.mkdirSync(targetPluginsDir, { recursive: true, mode: 0o755 });
  fs.chmodSync(targetPluginsDir, 0o755);

  for (const plugin of PLUGINS) {
    const destDir = path.join(targetPluginsDir, `${plugin.id}/${plugin.version}`);
    fs.mkdirSync(path.join(destDir, 'ui'), { recursive: true });
    fs.chmodSync(path.join(targetPluginsDir, plugin.id), 0o755);
    fs.chmodSync(destDir, 0o755);

    const binSrc = path.join(debugBinDir, plugin.crateName);
    const binDst = path.join(destDir, plugin.crateName);
    fs.copyFileSync(binSrc, binDst);
    fs.chmodSync(binDst, 0o755);

    const manifestDst = path.join(destDir, 'plugin.toml');
    fs.copyFileSync(path.join(projectRoot, plugin.sourceDir, 'plugin.toml'), manifestDst);
    fs.chmodSync(manifestDst, 0o644);

    const uiDst = path.join(destDir, 'ui/index.js');
    fs.copyFileSync(path.join(projectRoot, plugin.sourceDir, 'ui/index.js'), uiDst);
    fs.chmodSync(uiDst, 0o644);

    console.log(`[E2E Setup] Successfully installed ${plugin.id} at ${destDir}`);
  }

  // Install the untrusted third-party fixture under target/e2e-plugins
  const fixture = THIRD_PARTY_FIXTURE;
  const fixtureDest = path.join(targetPluginsDir, `${fixture.id}/${fixture.version}`);
  fs.mkdirSync(path.join(fixtureDest, 'ui'), { recursive: true });
  fs.chmodSync(path.join(targetPluginsDir, fixture.id), 0o755);
  fs.chmodSync(fixtureDest, 0o755);

  const fixtureBinSrc = path.join(debugBinDir, fixture.crateName);
  const fixtureBinDst = path.join(fixtureDest, fixture.crateName);
  fs.copyFileSync(fixtureBinSrc, fixtureBinDst);
  fs.chmodSync(fixtureBinDst, 0o755);

  const fixtureManifestDst = path.join(fixtureDest, 'plugin.toml');
  fs.copyFileSync(path.join(projectRoot, fixture.manifestDir, 'plugin.toml'), fixtureManifestDst);
  fs.chmodSync(fixtureManifestDst, 0o644);

  const fixtureUiDst = path.join(fixtureDest, 'ui/index.js');
  fs.copyFileSync(path.join(projectRoot, 'plugins/hello/ui/index.js'), fixtureUiDst);
  fs.chmodSync(fixtureUiDst, 0o644);

  console.log(`[E2E Setup] Successfully installed third-party fixture ${fixture.id} at ${fixtureDest}`);
}
