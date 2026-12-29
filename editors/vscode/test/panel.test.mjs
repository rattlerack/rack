// What the goal panel draws, and when it asks.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setTimeout as wait } from 'node:timers/promises';
import { rest } from '../src/panel/rest.ts';
import { build, draw, placeOf } from '../src/panel/view.ts';

const at = (line, file = 'lib.rt') => ({ uri: `file:///p/src/${file}`, range: { start: { line, character: 0 }, end: { line, character: 1 } } });
const goal = more => ({ name: 'returns', answer: 'two-returns', statement: 'result ≡ value', names: 'value = args.value', why: 'at `known.args.low` = `1`', known: 'a : ℕ\nb : ℕ', cut: false, lastSeen: false, location: at(8), start: 'pub two-returns', canStart: true, whyNot: null, answered: null, ...more });
const answer = more => ({ state: 'openGoals', message: '1 open goal', checking: false, edited: false, function: { name: 'two', location: at(4) }, goals: [goal()], nearest: 0, moreGoals: 0, log: '/h/reports/check.log', errors: [], advice: '', proofs: [], functions: [], ...more });

/** All parts of what is drawn, whole. */
const all = parts => parts.flatMap(x => [x, ...all(x.parts ?? [])]);
const texts = parts => all(parts).map(x => x.text).filter(t => t !== undefined);

test('a goal is drawn with why it is open, what is known, and what can be done', () => {
	const parts = draw(answer({}));
	assert.deepEqual(texts(parts), ['two', 'returns, line 9', 'result ≡ value', 'where value = args.value', 'Why it is open', 'at `known.args.low` = `1`', 'What is known (2 lines)', 'a : ℕ\nb : ℕ', 'Start the proof two-returns', 'Copy its start', 'Go to line 9']);
	assert.equal(all(parts).find(x => x.look === 'goal').open, true);
	// Of several, the one nearest the cursor is open.
	const several = draw(answer({ goals: [goal(), goal({ answer: 'two-other' })], nearest: 1, edited: true, moreGoals: 1 }));
	assert.deepEqual(all(several).filter(x => x.look === 'goal').map(x => x.open), [false, true]);
	assert.ok(all(several).some(x => x.look === 'old') && texts(several).some(t => t === '1 more open goal: see /h/reports/check.log.'));
	// One that cannot be started says why, and leads to the answer that is there.
	const there = draw(answer({ goals: [goal({ canStart: false, start: null, lastSeen: true, location: null, whyNot: 'it is not `pub`', answered: at(3, 'Lib.antt') })] }));
	assert.ok(['returns, as it was last open', 'it is not `pub`', 'Go to its answer, Lib.antt:4'].every(t => texts(there).includes(t)), texts(there).join('\n'));
	assert.ok(!all(there).some(x => x.act?.do === 'start' || x.act?.do === 'copy'));
});

test('without goals it leads to proofs, errors and the functions that have some', () => {
	const parts = draw(answer({ goals: [], function: null, errors: [{ message: 'no', place: 'proofs/Lib.antt:3', location: at(2) }, { message: 'nor', place: null, location: null }], proofs: [{ name: 'two', location: at(1, 'Lib.antt') }], functions: [{ name: 'f', goals: 2, location: at(7) }], advice: 'give those' }));
	assert.deepEqual(texts(parts), ['Errors', 'no', 'Go to proofs/Lib.antt:3', 'nor', 'What the compiler advises', 'give those', 'Copy', 'Proofs', 'two, Lib.antt:2', 'Functions here with open goals', 'f, 2 open goals']);
	assert.deepEqual(draw(answer({ goals: [], function: null })), []);
});

test('without a rack it leads to one', () => {
	const none = more => draw(answer({ state: 'noRack', message: 'rack is not installed', function: null, goals: [], nearest: null, ...more }));
	const buttons = parts => all(parts).filter(x => x.act !== undefined).map(x => [x.text, x.act.do, x.look]);
	assert.deepEqual(buttons(none({ installs: true })), [['Install rack', 'install', undefined], ['How to Install', 'howTo', 'second'], ['Try Again', 'again', 'second']]);
	assert.ok(texts(none({ installs: true })).some(t => t.includes('runs nothing') && t.includes('press Enter')));
	// Where it has no commands, the page is what it leads to.
	assert.deepEqual(buttons(none({ installs: false })), [['How to Install', 'howTo', undefined], ['Try Again', 'again', 'second']]);
	// While the command runs, nothing is offered but the way to its terminal.
	assert.deepEqual(buttons(none({ state: 'installing' })), [['Show the Terminal', 'install', 'second']]);
});

const HOSTILE = '</pre><img src=x onerror="alert(1)"><script>alert(1)</script><a href="command:workbench.action.terminal.new">x</a>[y](command:z)&lt;';

test('nothing that a goal says becomes markup or a command', () => {
	const h = HOSTILE;
	const place = { ...at(1), uri: h };
	const a = answer({
		message: h, function: { name: h, location: place }, advice: h, moreGoals: 1, log: h,
		goals: [goal({ name: h, answer: h, statement: h, names: h, why: h, known: h, start: h, whyNot: h, cut: true, answered: place, location: place })],
		errors: [{ message: h, place: h, location: place }], proofs: [{ name: h, location: place }], functions: [{ name: h, goals: 1, location: place }],
	});
	const parts = all(draw(a));
	const tags = new Set(['button', 'details', 'div', 'h2', 'h3', 'li', 'p', 'pre', 'section', 'summary', 'ul']);
	const looks = new Set([undefined, 'code', 'goal', 'link', 'note', 'old', 'row', 'second']);
	assert.ok(parts.every(x => tags.has(x.tag) && looks.has(x.look)));
	// A button names what it is for by a word of the panel's own and a number.
	const acts = parts.filter(x => x.act !== undefined).map(x => x.act);
	assert.ok(acts.length >= 8 && acts.every(x => ['open', 'start', 'copy', 'copyAdvice'].includes(x.do) && (x.index === undefined || Number.isInteger(x.index)) && !JSON.stringify(x).includes('<')));
	assert.ok(parts.some(x => x.text === h), 'the words are shown as they are');
	// The page is made of elements and text: a document that has nothing else is enough.
	const seen = [];
	const page = {
		make: (tag, look, text) => ({ tag, look, text, parts: [] }),
		put: (into, more) => into.parts.push(...more),
		button: (e, act) => seen.push([e.tag, act.do]),
		fold: e => seen.push([e.tag]),
	};
	const made = draw(a).map(x => build(page, x));
	assert.equal(all(made).length, parts.length);
	assert.ok(seen.every(([tag, act]) => tag === (act === undefined ? 'details' : 'button')));
});

test('the page has no way to read markup, and its policy allows none', async () => {
	const { readFileSync } = await import('node:fs');
	const read = file => readFileSync(new URL(`../src/${file}`, import.meta.url), 'utf8');
	assert.doesNotMatch(read('panel/page.ts') + read('panel/view.ts'), /innerHTML|outerHTML|insertAdjacentHTML|document\.write|DOMParser|\beval\b|createContextualFragment|\.href/);
	assert.match(read('goals.ts'), /default-src 'none'; style-src \$\{webview\.cspSource\}; script-src 'nonce-\$\{nonce\}'"/);
	assert.doesNotMatch(read('goals.ts'), /enableCommandUris/);
});

test('all of it is reached by keyboard and named for a screen reader', () => {
	const parts = all(draw(answer({ errors: [{ message: 'no', place: 'x:3', location: at(2) }], advice: 'give', proofs: [{ name: 'two', location: at(1) }] })));
	// What is pressed is a button and what folds is a details with its summary first: a keyboard reaches both, and each has words.
	assert.ok(parts.every(x => (x.act !== undefined) === (x.tag === 'button') && (x.tag !== 'button' || x.text.length > 0)));
	assert.ok(parts.filter(x => x.tag === 'details').every(x => x.key !== undefined && x.parts[0].tag === 'summary' && x.parts[0].text.length > 0));
	// Two buttons that a person may stand on are never one.
	const keys = parts.filter(x => x.key !== undefined).map(x => x.key);
	assert.equal(new Set(keys).size, keys.length);
});

test('a button leads only to a place of the answer', () => {
	const a = answer({});
	assert.deepEqual([placeOf(a, 'function', 0), placeOf(a, 'goals', 0)], [at(4), at(8)]);
	for (const [list, index] of [['goals', 7], ['answered', 0], ['errors', 0], ['proofs', -1], ['functions', 0], ['constructor', 0]]) {
		assert.equal(placeOf(a, list, index), null, list);
	}
});

test('it asks when the cursor rests, not at each step', async () => {
	let asked = 0;
	const moved = rest(() => asked++, 40);
	for (let i = 0; i < 10; i++) {
		moved();
		await wait(5);
	}
	assert.equal(asked, 0);
	await wait(80);
	assert.equal(asked, 1);
	moved();
	moved.stop();
	await wait(80);
	assert.equal(asked, 1);
});
