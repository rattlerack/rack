// Runs three suites in a real VS Code, on a project that rack makes: untrusted.cjs in a folder that nobody trusts, without-rack.cjs
// where no rack is, and suite.cjs with one.
// The system is one that src/install.ts has commands for, and on a Mac Homebrew has installed no rack.
//
//   RACK_TEST_RACK   the rack to test, which can check a project here
//   RACK_TEST_CODE   a VS Code executable; without it, one is downloaded into .vscode-test

import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runTests } from '@vscode/test-electron';

const rack = process.env.RACK_TEST_RACK;
if (!rack) {
	throw new Error('RACK_TEST_RACK names no rack');
}
const root = new URL('../..', import.meta.url).pathname;
// Short: VS Code makes a socket in its user folder, whose path may have 103 bytes.
const temp = mkdtempSync(join(tmpdir(), 'rack-vscode-'));
try {
	const run = (dir, ...args) => execFileSync(rack, ['-q', '--no-input', ...args], { cwd: dir, stdio: 'inherit' });
	run(temp, 'init', 'clamps', '--kind', 'lib');
	const project = join(temp, 'clamps');
	run(project, 'lock');
	// A home of its own has no keychain on a Mac, which then asks the person for one, and VS Code waits: it keeps its secrets in memory.
	const secrets = process.platform === 'darwin' ? ['--use-inmemory-secretstorage'] : [];
	// Started in a terminal of VS Code, this variable would have it run as Node.
	delete process.env.ELECTRON_RUN_AS_NODE;
	const test = async (suite, settings, env, trusted = true) => {
		const user = join(temp, suite);
		mkdirSync(join(user, 'User'), { recursive: true });
		writeFileSync(join(user, 'User', 'settings.json'), JSON.stringify({ ...settings, 'telemetry.telemetryLevel': 'off', 'update.mode': 'none', 'extensions.autoCheckUpdates': false }));
		await runTests({
			vscodeExecutablePath: process.env.RACK_TEST_CODE,
			extensionDevelopmentPath: root,
			extensionTestsPath: join(root, 'test/host', `${suite}.cjs`),
			extensionTestsEnv: env,
			// Without it, VS Code is told to trust every folder.
			enableWorkspaceTrust: !trusted,
			launchArgs: [project, '--user-data-dir', user, '--extensions-dir', join(temp, 'extensions'), '--disable-extensions', '--skip-welcome', '--disable-gpu', ...secrets],
		});
	};
	// A home of its own: a person's settings of the shell can keep it from reporting what runs in a terminal. VSCODE_CLI keeps VS Code
	// from reading PATH from a login shell.
	mkdirSync(join(temp, 'home'));
	// This one leaves a file where it was started. A folder that nobody trusts opens restricted, and VS Code asks nothing.
	const [marker, starts] = [join(temp, 'started'), join(temp, 'rack-that-tells')];
	writeFileSync(starts, `#!/bin/sh\necho "$@" >> '${marker}'\nexec '${rack}' "$@"\n`, { mode: 0o755 });
	await test('untrusted', { 'rack.path': starts, 'security.workspace.trust.startupPrompt': 'never', 'security.workspace.trust.banner': 'never' }, { RACK_TEST_STARTED: marker }, false);
	await test('without-rack', {}, { HOME: join(temp, 'home'), PATH: join(temp, 'bin'), XDG_DATA_HOME: join(temp, 'data'), VSCODE_CLI: '1' });
	await test('suite', { 'rack.path': rack }, {});
} finally {
	rmSync(temp, { recursive: true, force: true });
}
