// Runs in VS Code's extension host, where no rack is: what a person sees of a project there, and of a rack that appears.
const assert = require('node:assert/strict');
const { mkdirSync, rmSync, writeFileSync } = require('node:fs');
const { dirname, join } = require('node:path');
const { commands, env, extensions, workspace, window } = require('vscode');

// It reads the terminal through the clipboard, which is the person's: the text that was there is put back.
exports.run = async () => {
	const kept = await env.clipboard.readText();
	try {
		await without();
	} finally {
		await env.clipboard.writeText(kept);
	}
};

const without = async () => {
	const source = await workspace.openTextDocument(join(workspace.workspaceFolders[0].uri.fsPath, 'src/lib.rt'));
	await window.showTextDocument(source);
	const panel = await extensions.getExtension('BahramJoharshamshiri.rattlerack').activate();
	// A panel that is not open, or whose page is still loading, does not answer.
	const answers = () => Promise.race([panel.drawn(), new Promise(r => setTimeout(r, 500))]);
	const shows = async (...parts) => {
		let page;
		for (const end = Date.now() + 30_000; !parts.every(p => page?.drawn.includes(p)); page = await answers()) {
			assert.ok(Date.now() < end, `the panel shows ${page?.drawn ?? 'nothing'}, not ${parts}`);
		}
	};
	// It opens by itself, and the cursor stays in the file.
	await shows('rack is not installed, so nothing here is checked.', 'Install rack', 'How to Install', 'Try Again');
	assert.equal(window.activeTextEditor?.document, source);
	assert.match(panel.warning(), /^rack is not installed/);
	await panel.act({ do: 'again' });
	await shows('rack is still not found on PATH, nor where `rack setup` puts it, so nothing here is checked.', 'Try Again');
	// The commands are typed into a terminal and not run: they are the last thing on its screen.
	await panel.act({ do: 'install' });
	const terminal = window.terminals.find(t => t.name === 'Install rack');
	const screen = async () => {
		await commands.executeCommand('workbench.action.terminal.selectAll');
		await commands.executeCommand('workbench.action.terminal.copySelection');
		return (await env.clipboard.readText()).replace(/\s+/g, ' ').trim();
	};
	// On a Mac the PATH here lacks Homebrew, so the line names its folder.
	const line = process.platform === 'darwin' ? /brew install rattlerack\/tap\/rack && \/opt\/homebrew\/bin\/rack setup$/ : /&& rack setup$/;
	let typed = '';
	for (const end = Date.now() + 20_000; !line.test(typed); typed = await screen()) {
		assert.ok(Date.now() < end, `the terminal shows ${typed}`);
		await new Promise(r => setTimeout(r, 250));
	}
	await new Promise(r => setTimeout(r, 1_000));
	assert.equal(await screen(), typed);
	// Pressed again, it leads to the same terminal.
	await panel.act({ do: 'install' });
	assert.deepEqual(window.terminals.filter(t => t.name === 'Install rack'), [terminal]);
	// In place of the line, which is never run here, a command that names rack and ends when it is told to.
	const end = join(dirname(process.env.XDG_DATA_HOME), 'end');
	const installing = process.platform === 'darwin'
		? 'rack is being installed in the terminal. Homebrew may ask there whether to trust and load rattlerack/tap/rack, since it is not one of its own formulas: press y to go on.'
		: 'rack is being installed in the terminal, which may ask you something.';
	const runs = async status => {
		rmSync(end, { force: true });
		terminal.sendText('\x15', false);
		terminal.sendText(`: rack; until [ -e '${end}' ]; do /bin/sleep 0.1; done; (exit ${status})`);
		await warns(installing);
	};
	const warns = async text => {
		for (const late = Date.now() + 20_000; panel.warning() !== text;) {
			assert.ok(Date.now() < late, `the warning is ${panel.warning()}, not ${text}`);
			await new Promise(r => setTimeout(r, 100));
		}
	};
	await runs(100);
	await shows('rack is being installed', 'Show the Terminal');
	writeFileSync(end, '');
	await shows('rack is not installed: the line in the terminal stopped, and the terminal says why.', 'press the up arrow and Enter there.', 'Install rack');
	// One that is there now is found, though this one knows no `lsp`.
	const rack = join(process.env.XDG_DATA_HOME, 'rattlerack', 'bin', 'rack');
	mkdirSync(dirname(rack), { recursive: true });
	writeFileSync(rack, '#!/bin/sh\nexit 2\n', { mode: 0o755 });
	await panel.act({ do: 'again' });
	const old = `${rack} is too old to serve an editor: run \`rack self update\`.`;
	await shows(old, 'Try Again');
	// It opened by itself once: whoever closes it is told in the language status alone, until a rack serves.
	await commands.executeCommand('workbench.action.closeAuxiliaryBar');
	await panel.act({ do: 'again' });
	for (let i = 0; i < 6; i++) {
		assert.equal(await answers(), undefined, 'the panel opened again');
	}
	assert.equal(panel.warning(), old);
	assert.equal(panel.opened(), true);
	const hello = '{"jsonrpc":"2.0","id":0,"result":{"capabilities":{}}}';
	// A rack that is there while the command still runs is left alone until it has ended.
	await runs(0);
	writeFileSync(rack, `#!/bin/sh\ncase "$*" in *--help*) exit 0 ;; esac\nprintf 'Content-Length: ${hello.length}\\r\\n\\r\\n${hello}'\nexec /bin/cat > /dev/null\n`, { mode: 0o755 });
	await new Promise(r => setTimeout(r, 5_000));
	assert.match(panel.warning() ?? 'it serves already', /^rack is being installed/);
	writeFileSync(end, '');
	await warns(undefined);
	assert.equal(panel.opened(), false);
	assert.equal(panel.answer().state, 'noProject');
};
