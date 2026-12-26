// Runs suite.cjs in a real VS Code, on a project that rack makes.
//
//   RACK_TEST_RACK   the rack to test, which can check a project here
//   RACK_TEST_CODE   a VS Code executable; without it, one is downloaded into .vscode-test
//   RACK_TEST_SHOT   a command that is run when the goal panel shows a goal, such as one that takes the docs' picture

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
	const user = join(temp, 'user');
	mkdirSync(join(user, 'User'), { recursive: true });
	writeFileSync(join(user, 'User', 'settings.json'), JSON.stringify({ 'rack.path': rack, 'telemetry.telemetryLevel': 'off', 'update.mode': 'none', 'extensions.autoCheckUpdates': false }));
	// Started in a terminal of VS Code, this variable would have it run as Node.
	delete process.env.ELECTRON_RUN_AS_NODE;
	await runTests({
		vscodeExecutablePath: process.env.RACK_TEST_CODE,
		extensionDevelopmentPath: root,
		extensionTestsPath: join(root, 'test/host/suite.cjs'),
		launchArgs: [project, '--user-data-dir', user, '--extensions-dir', join(temp, 'extensions'), '--disable-extensions', '--disable-workspace-trust', '--skip-welcome', '--disable-gpu'],
	});
} finally {
	rmSync(temp, { recursive: true, force: true });
}
