// The panel's page, in its webview: it draws the answers that the extension hands it, and says which button was pressed.

import { type Act, type Answer, type Page, build, draw } from './view';

declare function acquireVsCodeApi(): { postMessage(message: unknown): void };

const editor = acquireVsCodeApi();
const status = document.getElementById('status') as HTMLElement;
const body = document.getElementById('body') as HTMLElement;

/** What a person folded or unfolded, by key, for as long as the same function is shown. */
let folded = new Map<string, boolean>();
let shown = '';
let of = '';
/** The number of the answer that is drawn, by which the extension knows what a button is about. */
let serial = 0;

const page: Page<HTMLElement> = {
	make(tag, look, text) {
		const e = document.createElement(tag);
		if (look !== undefined) {
			e.className = look;
		}
		if (text !== undefined) {
			e.textContent = text;
		}
		return e;
	},
	put(into, parts) {
		into.append(...parts);
	},
	button(e, act: Act, key) {
		e.setAttribute('type', 'button');
		e.dataset.key = key;
		e.addEventListener('click', () => editor.postMessage({ serial, act }));
	},
	fold(e, key, open) {
		const details = e as HTMLDetailsElement;
		details.open = folded.get(key) ?? open;
		const summary = details.firstElementChild as HTMLElement;
		summary.dataset.key = key;
		// Enter and the space bar click it too, before it folds.
		summary.addEventListener('click', () => folded.set(key, !details.open));
	},
};

function show(answer: Answer): void {
	// It is announced when it changes, and only then.
	if (status.textContent !== answer.message) {
		status.textContent = answer.message;
	}
	const name = answer.function?.name ?? '';
	if (name !== of) {
		[of, folded] = [name, new Map()];
	}
	const parts = draw(answer);
	const now = JSON.stringify(parts);
	if (now === shown) {
		return;
	}
	shown = now;
	// Whoever stands on a button goes on standing on it.
	const key = (document.activeElement as HTMLElement | null)?.dataset.key;
	body.replaceChildren(...parts.map(x => build(page, x)));
	if (key !== undefined) {
		[...body.querySelectorAll<HTMLElement>('[data-key]')].find(e => e.dataset.key === key)?.focus();
	}
}

window.addEventListener('message', e => {
	const message = e.data as { serial: number; answer: Answer; tell?: boolean };
	serial = message.serial;
	show(message.answer);
	if (message.tell) {
		editor.postMessage({ serial, drawn: `${status.textContent}\n${body.innerText}`, elements: [...new Set([...body.querySelectorAll('*')].map(x => x.localName))] });
	}
});
editor.postMessage({ ready: true });
