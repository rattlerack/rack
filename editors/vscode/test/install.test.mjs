// What installs rack on each system, in the extension and in rack's README, held to the install page.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { APT, installingOn, MAC, PAGE, wayFor } from '../src/install.ts';

const system = more => ({ platform: 'linux', arch: 'x64', release: '', root: false, brew: undefined, ...more });
const release = (id, version, name) => `PRETTY_NAME="${name}"\nID=${id}\nVERSION_ID="${version}"\nID_LIKE=debian\n`;
const debian = release('debian', '13', 'Debian GNU/Linux 13 (trixie)');

const textOf = path => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8');
/** The blocks of commands in a text, and the commands of blocks, one that is broken over lines being one. */
const blocksOf = text => [...text.matchAll(/^```sh\n([\s\S]*?)^```$/gm)].map(m => m[1].trim());
const commandsOf = blocks => blocks.flatMap(b => b.replaceAll(/ \\\n +/g, ' ').split('\n'));
const onAMac = () => blocksOf(/^## Install on a Mac\n([\s\S]*?)^## /m.exec(textOf('docs/how-to/install-rack.md'))[1]);

test('a Mac is given the commands of the install page', () => {
	assert.deepEqual(MAC, commandsOf(onAMac()));
	assert.deepEqual(wayFor(system({ platform: 'darwin', arch: 'arm64', brew: '' })), { line: 'brew install rattlerack/tap/rack && rack setup' });
	// Where the PATH lacks Homebrew's folder, it lacks the new rack too.
	assert.deepEqual(wayFor(system({ platform: 'darwin', arch: 'arm64', brew: '/opt/homebrew/bin/' })), { line: '/opt/homebrew/bin/brew install rattlerack/tap/rack && /opt/homebrew/bin/rack setup' });
});

test('the README gives the commands of the install page for each system, before its warnings', () => {
	const readme = textOf('README.md'), install = readme.indexOf('\n## Install\n'), warnings = readme.indexOf('\n> **');
	assert.ok(install > 0 && install < warnings, 'the warnings come after the section Install');
	const [, mac, linux] = /^### On a Mac\n([\s\S]*?)^### On Ubuntu and Debian\n([\s\S]*?)^### /m.exec(readme.slice(install, warnings));
	assert.deepEqual(blocksOf(mac), onAMac());
	assert.deepEqual(commandsOf(blocksOf(linux)), APT);
	// What is pasted after an install, in one block with it, answers what Homebrew or apt asks.
	for (const block of blocksOf(linux)) {
		assert.doesNotMatch(block, /install .*\n/);
	}
});

test('on a Mac, the page and the panel say what Homebrew may ask, and which key goes on', () => {
	const page = readFileSync(new URL('../../../docs/how-to/install-rack.md', import.meta.url), 'utf8').replace(/\s+/g, ' ');
	assert.match(page, /Homebrew may ask whether to trust and load `rattlerack\/tap\/rack`, .*?: press `y` to go on\./);
	assert.match(installingOn('darwin'), /Homebrew may ask there whether to trust and load rattlerack\/tap\/rack, .*: press y to go on\.$/);
	assert.equal(installingOn('linux'), 'rack is being installed in the terminal, which may ask you something.');
});

test('Ubuntu and Debian are given the apt commands, and root those without sudo', () => {
	for (const [id, version] of [['ubuntu', '24.04'], ['debian', '12'], ['debian', '13']]) {
		assert.deepEqual(wayFor(system({ release: release(id, version, id) })), { line: APT.join(' && '), shell: '/bin/bash' });
	}
	const { line } = wayFor(system({ release: debian, root: true }));
	assert.doesNotMatch(line, /sudo/);
	assert.match(line, /^apt update && apt install -y curl gnupg && curl .* \| gpg --dearmor -o .* \| tee .* && apt install rack && /);
});

test('no line has a break in it, which would run what is before it', () => {
	for (const way of [system({ release: debian }), system({ release: debian, root: true }), system({ platform: 'darwin', arch: 'arm64', brew: '' })].map(wayFor)) {
		assert.doesNotMatch(way.line, /[\r\n]/);
	}
});

test('where rack cannot be installed so, it says what is missing and names the page', () => {
	const says = more => wayFor(system(more));
	assert.deepEqual(says({ platform: 'darwin', arch: 'arm64' }), { missing: 'On a Mac, Homebrew installs rack, and Homebrew is not installed either.', page: `${PAGE}#install-on-a-mac` });
	assert.deepEqual(says({ platform: 'darwin', arch: 'x64', brew: '' }), { missing: 'On a Mac, rack needs Apple silicon.', page: PAGE });
	assert.match(says({ release: release('fedora', '43', 'Fedora Linux 43') }).missing, /on Fedora Linux 43: /);
	assert.match(says({ release: release('ubuntu', '22.04', 'Ubuntu 22.04.5 LTS') }).missing, /on Ubuntu 22\.04\.5 LTS: /);
	assert.match(says({}).missing, /on this Linux: /);
	assert.match(says({ release: debian, arch: 'arm64' }).missing, /on this system: /);
	assert.match(says({ platform: 'win32' }).missing, /on this system: /);
});
