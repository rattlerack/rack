// What the goal panel draws for an answer of `rack/goals`: a tree of a few fixed tags. All that the answer says comes to be
// text and nothing else, and a button says by numbers alone what of the answer it is for.

export interface Location {
	uri: string;
	range: { start: { line: number; character: number }; end: { line: number; character: number } };
}

export interface Goal {
	name: string;
	answer: string;
	statement: string;
	names: string;
	why: string;
	known: string;
	cut: boolean;
	lastSeen: boolean;
	location: Location | null;
	start: string | null;
	canStart: boolean;
	whyNot: string | null;
	answered: Location | null;
}

/** The state of an answer that the extension gives itself, when there is no rack that can serve it. */
export const NO_RACK = 'noRack';
/** The state while the command that installs rack runs in its terminal. */
export const INSTALLING = 'installing';

/** An answer of `rack/goals`, as docs/reference/cli.md has it. */
export interface Answer {
	state: string;
	message: string;
	checking: boolean;
	edited: boolean;
	function: { name: string; location: Location } | null;
	goals: Goal[];
	nearest: number | null;
	moreGoals: number;
	/** The log that has all that the check said, when it left one. */
	log: string | null;
	errors: { message: string; place: string | null; location: Location | null }[];
	advice: string;
	proofs: { name: string; location: Location }[];
	functions: { name: string; goals: number; location: Location }[];
	/** Of the extension's own answer without a rack: whether it has the commands that install one here. */
	installs?: boolean;
}

export type List = 'function' | 'goals' | 'answered' | 'errors' | 'proofs' | 'functions';

/** What a button asks for: a place to open, a proof to start or a text to copy, by its index in the answer. */
export type Act = { do: 'open'; list: List; index: number } | { do: 'start' | 'copy'; index: number } | { do: 'copyAdvice' | 'install' | 'howTo' | 'again' };

export type Tag = 'button' | 'details' | 'div' | 'h2' | 'h3' | 'li' | 'p' | 'pre' | 'section' | 'summary' | 'ul';
export type Look = 'code' | 'goal' | 'link' | 'note' | 'old' | 'row' | 'second';

export interface Part {
	tag: Tag;
	look?: Look;
	text?: string;
	parts?: Part[];
	act?: Act;
	/** Tells a part that a person opens or stands on from the others, from one answer to the next. */
	key?: string;
	open?: boolean;
}

const p = (text: string, look?: Look): Part => ({ tag: 'p', text, look });
const code = (text: string): Part => ({ tag: 'pre', text, look: 'code' });

function link(text: string, list: List, index: number): Part {
	return { tag: 'button', look: 'link', text, act: { do: 'open', list, index }, key: `${list} ${index}` };
}

function count(n: number, what: string): string {
	return `${n} ${what}${n === 1 ? '' : 's'}`;
}

/** Where a place is, in words: its file's name and its line. */
function where(at: Location): string {
	const file = at.uri.slice(at.uri.lastIndexOf('/') + 1);
	return `${file}:${at.range.start.line + 1}`;
}

function goal(g: Goal, i: number, open: boolean, whole: string): Part {
	const parts: Part[] = [code(g.statement)];
	if (g.names !== '') {
		parts.push(p(`where ${g.names}`));
	}
	if (g.why !== '') {
		parts.push({ tag: 'h3', text: 'Why it is open' }, code(g.why));
	}
	if (g.known !== '') {
		const lines = count(g.known.split('\n').length, 'line');
		parts.push({ tag: 'details', key: `known ${g.answer}`, parts: [{ tag: 'summary', text: `What is known (${lines})` }, code(g.known)] });
	}
	if (g.cut) {
		parts.push(p(`Some of this is cut. It is whole in ${whole}.`, 'note'));
	}
	const row: Part[] = [];
	if (g.canStart) {
		row.push({ tag: 'button', text: `Start the proof ${g.answer}`, act: { do: 'start', index: i }, key: `start ${g.answer}` });
	}
	if (g.start !== null) {
		row.push({ tag: 'button', look: 'second', text: 'Copy its start', act: { do: 'copy', index: i }, key: `copy ${g.answer}` });
	}
	if (g.location !== null) {
		row.push(link(`Go to line ${g.location.range.start.line + 1}`, 'goals', i));
	}
	if (g.answered !== null) {
		row.push(link(`Go to its answer, ${where(g.answered)}`, 'answered', i));
	}
	if (row.length > 0) {
		parts.push({ tag: 'div', look: 'row', parts: row });
	}
	if (g.whyNot !== null) {
		parts.push(p(g.whyNot, 'note'));
	}
	const at = g.location === null ? '' : `, line ${g.location.range.start.line + 1}`;
	const title = g.lastSeen ? `${g.name}, as it was last open` : `${g.name}${at}`;
	return { tag: 'details', look: 'goal', key: `goal ${g.answer}`, open, parts: [{ tag: 'summary', text: title }, ...parts] };
}

/** The panel below its first line, which is the answer's `message`. */
export function draw(a: Answer): Part[] {
	const out: Part[] = [];
	if (a.state === NO_RACK) {
		const row: Part[] = [{ tag: 'button', look: a.installs ? 'second' : undefined, text: 'How to Install', act: { do: 'howTo' }, key: 'howTo' }, { tag: 'button', look: 'second', text: 'Try Again', act: { do: 'again' }, key: 'again' }];
		if (a.installs) {
			row.unshift({ tag: 'button', text: 'Install rack', act: { do: 'install' }, key: 'install' });
		}
		out.push({ tag: 'div', look: 'row', parts: row });
		if (a.installs) {
			out.push(p('Install rack types the commands into a terminal and runs nothing. Read them there, then press Enter to run them.', 'note'));
		}
	}
	if (a.state === INSTALLING) {
		out.push({ tag: 'div', look: 'row', parts: [{ tag: 'button', look: 'second', text: 'Show the Terminal', act: { do: 'install' }, key: 'install' }] });
	}
	if (a.function !== null) {
		out.push({ tag: 'h2', parts: [link(a.function.name, 'function', 0)] });
	}
	const whole = a.log ?? 'the check\'s log, which `rack path log` finds';
	const goals = a.goals.map((g, i) => goal(g, i, a.goals.length === 1 || i === a.nearest, whole));
	if (a.moreGoals > 0) {
		goals.push(p(`${count(a.moreGoals, 'more open goal')}: see ${whole}.`, 'note'));
	}
	if (goals.length > 0) {
		out.push({ tag: 'section', look: a.edited ? 'old' : undefined, parts: goals });
	}
	const list = (title: string, parts: Part[]) => {
		if (parts.length > 0) {
			out.push({ tag: 'section', parts: [{ tag: 'h3', text: title }, { tag: 'ul', parts }] });
		}
	};
	list('Errors', a.errors.map((e, i) => ({ tag: 'li', parts: [code(e.message), ...(e.location === null ? e.place === null ? [] : [p(e.place)] : [link(`Go to ${e.place ?? where(e.location)}`, 'errors', i)])] })));
	if (a.advice !== '') {
		const copy: Part = { tag: 'button', look: 'second', text: 'Copy', act: { do: 'copyAdvice' }, key: 'copyAdvice' };
		out.push({ tag: 'section', parts: [{ tag: 'h3', text: 'What the compiler advises' }, code(a.advice), { tag: 'div', look: 'row', parts: [copy] }] });
	}
	list('Proofs', a.proofs.map((x, i) => ({ tag: 'li', parts: [link(`${x.name}, ${where(x.location)}`, 'proofs', i)] })));
	list('Functions here with open goals', a.functions.map((x, i) => ({ tag: 'li', parts: [link(`${x.name}, ${count(x.goals, 'open goal')}`, 'functions', i)] })));
	return out;
}

/** The place of an answer that a button asks for. */
export function placeOf(a: Answer, list: List, index: number): Location | null {
	switch (list) {
		case 'function': return a.function?.location ?? null;
		case 'goals': return a.goals[index]?.location ?? null;
		case 'answered': return a.goals[index]?.answered ?? null;
		case 'errors': return a.errors[index]?.location ?? null;
		case 'proofs': return a.proofs[index]?.location ?? null;
		case 'functions': return a.functions[index]?.location ?? null;
		default: return null;
	}
}

/** A document, as far as the panel makes one: it has no way to read markup. */
export interface Page<E> {
	make(tag: Tag, look: Look | undefined, text: string | undefined): E;
	put(into: E, parts: E[]): void;
	button(e: E, act: Act, key: string): void;
	fold(e: E, key: string, open: boolean): void;
}

export function build<E>(page: Page<E>, part: Part): E {
	const e = page.make(part.tag, part.look, part.text);
	page.put(e, (part.parts ?? []).map(x => build(page, x)));
	if (part.act !== undefined) {
		page.button(e, part.act, part.key ?? '');
	} else if (part.key !== undefined) {
		page.fold(e, part.key, part.open ?? false);
	}
	return e;
}
