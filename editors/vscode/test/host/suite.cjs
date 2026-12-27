// Runs in VS Code's extension host: what a person sees of a project there.
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { Position, Range, Selection, WorkspaceEdit, commands, env, extensions, languages, workspace, window } = require('vscode');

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

	// The panel shows the goal of the function at the cursor, and follows it.
	const panel = await extensions.getExtension('BahramJoharshamshiri.rattlerack').activate();
	await commands.executeCommand('rack.goals.focus');
	await window.showTextDocument(source);
	const line = text => source.getText().split('\n').findIndex(l => l.includes(text));
	const stand = at => {
		window.activeTextEditor.selection = new Selection(at, 0, at, 0);
	};
	const shows = (what, state) => until(what, 60_000, () => panel.answer().state === state && !panel.answer().checking && panel.answer());
	stand(line('if value < low'));
	const listed = await shows('goals in the panel', 'openGoals');
	assert.equal(listed.function.name, 'clamp');
	const page = await panel.drawn();
	for (const part of ['1 open goal', 'clamp', 'result ≡ value', 'Why it is open', 'Start the proof clamp-returns']) {
		assert.ok(page.drawn.includes(part), `${part} is not in ${page.drawn}`);
	}
	stand(line('fn clamps_into_the_range'));
	assert.equal((await shows('another function', 'noneListed')).function.name, 'clamps_into_the_range');
	stand(line('if value < low'));
	await shows('the goals again', 'openGoals');

	// What a goal says is text in the page, whatever it holds.
	const hostile = '</pre><img src=x><script>1</script><a href="command:x">y</a>';
	const goals = listed.goals.map(g => ({ ...g, statement: hostile, why: hostile, name: hostile }));
	panel.show({ ...listed, message: hostile, advice: hostile, goals });
	const drawn = await panel.drawn();
	assert.ok(drawn.drawn.includes(hostile) && !drawn.elements.some(e => ['img', 'script', 'a', 'iframe'].includes(e)), JSON.stringify(drawn));
	panel.show(listed);

	// Its button writes the start into proofs/Lib.antt, unsaved, and goes there; and the start can be copied.
	await panel.act({ do: 'copy', index: 0 });
	assert.equal(await env.clipboard.readText(), listed.goals[0].start);
	const lib = join(root, 'proofs/Lib.antt');
	const before = readFileSync(lib, 'utf8');
	await panel.act({ do: 'start', index: 0 });
	const proof = await until('started proof', 20_000, () => window.activeTextEditor?.document.uri.fsPath === lib && window.activeTextEditor.document);
	assert.ok(proof.isDirty && proof.getText().includes('\nclamp-returns known = grind_qf\n') && readFileSync(lib, 'utf8') === before);
	assert.ok(await proof.save());
	// The goal stays in sight in its proof, which does not check; and each leads to the other.
	const fails = await shows('proof that fails', 'proofFails');
	assert.ok(fails.function.name === 'clamp' && fails.goals[0].lastSeen && fails.errors.length === 1, JSON.stringify(fails));
	const [toProof] = await commands.executeCommand('vscode.executeImplementationProvider', source.uri, new Position(line('fn clamp('), 8));
	assert.equal((toProof.uri ?? toProof.targetUri).fsPath, lib);
	const [toFunction] = await commands.executeCommand('vscode.executeDeclarationProvider', proof.uri, window.activeTextEditor.selection.active);
	assert.equal((toFunction.uri ?? toFunction.targetUri).fsPath, source.uri.fsPath);
	await panel.act({ do: 'open', list: 'function', index: 0 });
	assert.equal(window.activeTextEditor.document.uri.fsPath, source.uri.fsPath);
	assert.equal(window.activeTextEditor.selection.active.line, line('fn clamp('));
	// Undone, proofs/ is as it was.
	await write(proof, before);
	await window.showTextDocument(source);

	await write(source, good.replace('        value\n', '        valu\n'));
	const error = await until('compile error', 60_000, () => marks().length === 1 && marks()[0]);
	assert.equal(source.getText(error.range), 'valu');

	await write(source, good);
	await until('mended file', 60_000, () => marks().length === 0);
	stand(line('fn clamp('));
	await shows('no open goal', 'noOpenGoal');

	// A name that is typed, and not saved, is offered with its signature; what is offered is about the text as it is now.
	const type = async text => {
		const edit = new WorkspaceEdit();
		const row = line('if value < low');
		edit.insert(source.uri, new Position(row, 0), `        ${text}\n`);
		assert.ok(await workspace.applyEdit(edit));
		const at = new Position(row, 8 + text.length);
		const list = await commands.executeCommand('vscode.executeCompletionItemProvider', source.uri, at, text.endsWith('.') ? '.' : undefined, 100);
		await commands.executeCommand('undo');
		return list.items;
	};
	const label = item => item.label.label ?? item.label;
	const all = await type('cla');
	const typed = all.find(i => label(i) === 'clamp' && i.detail?.startsWith('fn clamp('));
	assert.ok(typed, `clamp is not offered among ${JSON.stringify(all.slice(0, 20).map(i => [label(i), i.detail]))}`);
	assert.match(typed.documentation?.value ?? '', /ensures/);
	assert.ok((await type('asser')).some(i => label(i) === 'assert' && i.detail === 'macro_rules! assert'));
	assert.equal(source.getText(), good);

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
	// Its check ends before the editor does: one that is under way then still writes into the project, which is removed.
	await until('check of the formatted file', 20_000, () => panel.answer().checking);
	await until('end of that check', 60_000, () => !panel.answer().checking);
	assert.deepEqual(languages.getDiagnostics(spec.uri).map(m => m.message), []);
};
