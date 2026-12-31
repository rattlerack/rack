// The extension's shown name, which could be taken for an official one: whoever reads it reads there too that it is independent.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const NAME = 'Rattle Language Server by RattleRack';
// The title of the goals panel. VS Code shows none at all where it does not fit, and beside the title of another panel the whole name does not.
const PANEL = 'RattleRack';

test('the extension has one name wherever VS Code shows it, and its identifier stays', () => {
	const { publisher, name, displayName, contributes } = JSON.parse(read('../package.json'));
	// Another identifier would be another extension, and whoever has this one would get no more updates.
	assert.equal(`${publisher}.${name}`, 'BahramJoharshamshiri.rattlerack');
	assert.deepEqual([displayName, contributes.configuration.title], [NAME, NAME]);
	assert.deepEqual(contributes.viewsContainers.secondarySidebar.map(c => c.title), [PANEL]);
	assert.match(read('../src/extension.ts'), new RegExp(`new LanguageClient\\('rack', '${NAME}'`));
	assert.match(read('../src/goals.ts'), new RegExp(`warning\\.name = '${NAME}'`));
});

test('beside the name stands that the extension is independent', () => {
	const { description } = JSON.parse(read('../package.json'));
	assert.match(description, /^Independent extension for Rattle, not by its authors: /);
	const [title, first] = read('../README.md').split('\n\n');
	assert.equal(title, `# ${NAME}`);
	assert.match(first, /independent.* not affiliated with or endorsed by Rattle's authors\.$/);
	const guide = read('../../../docs/how-to/use-an-editor.md');
	assert.match(guide, new RegExp(`Install \\[${NAME}\\]\\(\\S+itemName=BahramJoharshamshiri\\.rattlerack\\)[^#]*?not affiliated with Rattle's authors`));
	// VS Code names the command after the panel's title and the view.
	for (const text of [guide, read('../README.md')]) {
		assert.match(text.replace(/\s+/g, ' '), new RegExp(`run \\*\\*${PANEL}: Focus on Goals View\\*\\* from the Command Palette`));
	}
	assert.match(guide, /^code --install-extension BahramJoharshamshiri\.rattlerack$/m);
});
