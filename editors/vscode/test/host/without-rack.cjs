// Runs in VS Code's extension host, where no rack is: what a person sees of a project there.
const assert = require('node:assert/strict');
const { join } = require('node:path');
const { commands, extensions, workspace, window } = require('vscode');

exports.run = async () => {
	await window.showTextDocument(await workspace.openTextDocument(join(workspace.workspaceFolders[0].uri.fsPath, 'src/lib.rt')));
	const panel = await extensions.getExtension('BahramJoharshamshiri.rattlerack').activate();
	await commands.executeCommand('rack.goals.focus');
	// A page that is still loading does not answer.
	const answers = () => Promise.race([panel.drawn(), new Promise(r => setTimeout(r, 500))]);
	let page;
	for (const end = Date.now() + 30_000; page === undefined; page = await answers()) {
		assert.ok(Date.now() < end, 'the panel shows nothing');
	}
	const { drawn } = page;
	for (const part of ['rack is not installed, so nothing here is checked.', 'How to Install', 'Try Again']) {
		assert.ok(drawn.includes(part), `${part} is not in ${drawn}`);
	}
};
