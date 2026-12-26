// Runs in VS Code's extension host: what a person sees of a project there.
const assert = require('node:assert/strict');
const { join } = require('node:path');
const { Position, Range, WorkspaceEdit, commands, languages, workspace, window } = require('vscode');

async function until(what, within, found) {
	const end = Date.now() + within;
	for (;;) {
		const it = await found();
		if (it) return it;
		assert.ok(Date.now() < end, `no ${what}`);
		await new Promise(r => setTimeout(r, 100));
	}
}

async function write(document, text) {
	const edit = new WorkspaceEdit();
	edit.replace(document.uri, new Range(new Position(0, 0), document.lineAt(document.lineCount - 1).range.end), text);
	assert.ok(await workspace.applyEdit(edit));
	assert.ok(await document.save());
}

exports.run = async () => {
	const root = workspace.workspaceFolders[0].uri.fsPath;
	const open = async file => {
		const document = await workspace.openTextDocument(join(root, file));
		await window.showTextDocument(document);
		return document;
	};
	const source = await open('src/lib.rt');
	assert.equal(source.languageId, 'rattle');
	assert.equal((await workspace.openTextDocument(join(root, 'rack.toml'))).languageId, 'rack-manifest');
	const marks = () => languages.getDiagnostics(source.uri);
	const good = source.getText();

	await write(source, good.replace('ensures { result ≡ specs.clamped value low high }', 'ensures { result ≡ value }'));
	const goal = await until('unproved goal', 120_000, () => marks().find(m => m.message.startsWith('not proved when `clamp` returns')));
	assert.equal(source.lineAt(goal.range.start.line).text.trim(), goal.range.isEmpty ? '' : source.getText(goal.range));
	assert.match(goal.message, /known\.args\.value/);
	assert.ok(marks().some(m => m.message.startsWith('`clamp` has goals')));

	await write(source, good.replace('        value\n', '        valu\n'));
	const error = await until('compile error', 60_000, () => marks().length === 1 && marks()[0]);
	assert.equal(source.getText(error.range), 'valu');

	await write(source, good);
	await until('mended file', 60_000, () => marks().length === 0);

	const spec = await open('specs/Lib.antt');
	assert.equal(spec.languageId, 'antt');
	const at = spec.positionAt(spec.getText().indexOf('= cond') + 2);
	const hovers = await until('hover', 60_000, async () => {
		const all = await commands.executeCommand('vscode.executeHoverProvider', spec.uri, at);
		return all.length > 0 && all;
	});
	assert.match(hovers[0].contents[0].value, /cond/);
	const [definition] = await commands.executeCommand('vscode.executeDefinitionProvider', spec.uri, at);
	assert.match((definition.uri ?? definition.targetUri).fsPath, /Bool\.antt$/);
	const tidy = spec.getText();
	await write(spec, tidy.replace('high = cond', 'high =    cond'));
	await commands.executeCommand('editor.action.formatDocument');
	await until('formatted file', 20_000, () => spec.getText() === tidy);
	await spec.save();
	assert.deepEqual(languages.getDiagnostics(spec.uri).map(m => m.message), []);
};
