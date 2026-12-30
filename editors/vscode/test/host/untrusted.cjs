// Runs in VS Code's extension host, in a folder that nobody trusts: rack is not started there, so no build script of the project runs.
const assert = require('node:assert/strict');
const { existsSync } = require('node:fs');
const { join } = require('node:path');
const { commands, extensions, workspace, window } = require('vscode');

exports.run = async () => {
	assert.equal(workspace.isTrusted, false, 'the folder is trusted, so this tells nothing');
	const source = await workspace.openTextDocument(join(workspace.workspaceFolders[0].uri.fsPath, 'src/lib.rt'));
	const editor = await window.showTextDocument(source);
	const panel = await extensions.getExtension('BahramJoharshamshiri.rattlerack').activate();
	// What starts a check in a trusted folder: the project is open, and a file of it is saved.
	await editor.edit(edit => edit.insert(source.positionAt(source.getText().length), '\n// edited\n'));
	assert.ok(await source.save());
	// Nothing opens the panel here but the person.
	await commands.executeCommand('rack.goals.focus');
	let page;
	for (const end = Date.now() + 30_000; !page?.drawn.includes('until you trust this folder'); page = await Promise.race([panel.drawn(), new Promise(r => setTimeout(r, 500))])) {
		assert.ok(Date.now() < end, `the panel shows ${page?.drawn ?? 'nothing'}`);
	}
	await new Promise(r => setTimeout(r, 3_000));
	assert.ok(!existsSync(process.env.RACK_TEST_STARTED), 'rack was started in a folder that nobody trusts');
};
