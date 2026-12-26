// The grammars, run as VS Code runs them.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import test from 'node:test';

const require = createRequire(import.meta.url);
const { INITIAL, Registry, parseRawGrammar } = require('vscode-textmate');
const oniguruma = require('vscode-oniguruma');

const root = new URL('..', import.meta.url).pathname;
const manifest = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
await oniguruma.loadWASM(readFileSync(require.resolve('vscode-oniguruma/release/onig.wasm')).buffer);
const registry = new Registry({
	onigLib: Promise.resolve({ createOnigScanner: s => new oniguruma.OnigScanner(s), createOnigString: s => new oniguruma.OnigString(s) }),
	loadGrammar: async scope => {
		const it = manifest.contributes.grammars.find(g => g.scopeName === scope);
		return it ? parseRawGrammar(readFileSync(join(root, it.path), 'utf8'), it.path) : null;
	},
});

/** Each line's tokens, as text and scopes, and how many regions are open after it. */
async function tokens(scope, text) {
	const grammar = await registry.loadGrammar(scope);
	let state = INITIAL;
	return text.split('\n').map(line => {
		const r = grammar.tokenizeLine(line, state);
		state = r.ruleStack;
		return { line, open: state.depth - 1, tokens: r.tokens.map(t => ({ text: line.slice(t.startIndex, t.endIndex), scopes: t.scopes })) };
	});
}

/** The innermost scope of the first token of `text` that holds `word`. */
function scopeOf(lines, word) {
	for (const { tokens } of lines) {
		const it = tokens.find(t => t.text.trim() === word);
		if (it) return it.scopes.at(-1);
	}
	assert.fail(`no token ${word}`);
}

const RATTLE = `//! A crate.
#[total]
pub fn clamp<'a>(value: &'a u8, low: u8) -> u8
    requires* bounds { low ≤ {high} }  // not AnTT
    ensures { result ≡ specs.clamped value low -- a } brace
    }
{
    let c = 'x';
    ghost seen: { ℕ } = { 0 };
    prove! { ok };
    if *value < low { low } else { panic!("no {c} \\n") }
}
struct Always { always: u8, ghost packed: { len ≤ 8 }, last: u8 }
`;

test('Rattle and the AnTT inside its clauses', async () => {
	const lines = await tokens('source.rattle', RATTLE);
	for (const [word, scope] of [
		['fn', 'keyword.control.rattle'], ['clamp', 'entity.name.function.rattle'], ['a', 'entity.name.type.lifetime.rattle'], ['u8', 'storage.type.rattle'],
		['requires', 'keyword.other.contract.rattle'], ['bounds', 'entity.name.label.rattle'], ['ghost', 'keyword.other.contract.rattle'], ["'x'", 'string.quoted.single.rattle'],
		['panic!', 'entity.name.function.macro.rattle'], ['Always', 'entity.name.type.rattle'], ['// not AnTT', 'comment.line.double-slash.rattle'],
	]) {
		assert.equal(scopeOf(lines, word), scope, word);
	}
	const embedded = lines.map(l => l.tokens.filter(t => t.scopes.includes('source.antt')).map(t => t.text).join(''));
	assert.equal(embedded[3], ' low ≤ {high} ');
	assert.equal(embedded[4], ' result ≡ specs.clamped value low -- a } brace');
	assert.equal(embedded[8], ' ℕ  0 ');
	assert.equal(embedded[9], ' ok ');
	// A field that is named as a clause is no clause.
	assert.equal(embedded[12], ' len ≤ 8 ');
	assert.equal(lines.at(-1).open, 0);
});

// Rattle's keywords (compiler/syntax/src/token.rt) and the words that begin a clause (specs/Lookahead.antt).
const KEYWORDS = 'Self as async await break const continue crate do dyn else ensures enum extern false final fn for ghost if impl in let loop match mod move mut pub ref requires return self static struct super trait true type unsafe use where while';
const CLAUSES = 'requires ensures always canceled panics_only_if spec total_if';

test('every keyword and clause of Rattle has a color', async () => {
	for (const word of KEYWORDS.split(' ')) {
		const [{ tokens: [first] }] = await tokens('source.rattle', `${word} `);
		assert.match(first.scopes.at(-1), /^(keyword|constant\.language|variable\.language)\./, word);
	}
	for (const word of CLAUSES.split(' ')) {
		const lines = await tokens('source.rattle', `    ${word} { x ≡ 1 }`);
		assert.equal(scopeOf(lines, word), 'keyword.other.contract.rattle');
		assert.ok(lines[0].tokens.some(t => t.scopes.includes('source.antt')), word);
	}
});

test('a manifest', async () => {
	const lines = await tokens('source.rack-manifest', '# x\nname = "a#b"\n[dependencies]\nschema = 1\nmembers = ["a"]\n');
	assert.equal(scopeOf(lines, 'name'), 'support.type.property-name.rack-manifest');
	assert.equal(scopeOf(lines, 'dependencies'), 'entity.name.section.rack-manifest');
	assert.equal(scopeOf(lines, 'a#b'), 'string.quoted.double.rack-manifest');
	assert.equal(lines.at(-1).open, 0);
});

// Rattle's formatter starts an item, and nothing else, at a line's first column: whatever a file holds, no region is open there.
const library = process.env.RACK_TEST_TOOLCHAIN && join(process.env.RACK_TEST_TOOLCHAIN, 'rattle/library');
test('no region runs over its end in the standard library', { skip: library ? false : 'needs RACK_TEST_TOOLCHAIN, an unpacked toolchain folder' }, async () => {
	const files = readdirSync(library, { recursive: true }).filter(f => f.endsWith('.rt'));
	assert.ok(files.length > 1000);
	const wrong = [];
	for (const f of files) {
		let open = 0;
		for (const [n, l] of (await tokens('source.rattle', readFileSync(join(library, f), 'utf8'))).entries()) {
			if (open > 0 && /^(pub |fn |impl|struct |enum |trait |use |mod |const |unsafe |#\[)/.test(l.line)) {
				wrong.push(`${f}:${n + 1}: ${l.line}`);
				break;
			}
			open = l.open;
		}
	}
	assert.deepEqual(wrong.slice(0, 20), [], `${wrong.length} files`);
});
