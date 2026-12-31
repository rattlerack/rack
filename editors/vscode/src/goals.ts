// The goal panel: a view that shows what `rack lsp` says of the function at the cursor. The server decides all of it.

import { randomBytes } from 'node:crypto';
import { Disposable, LanguageStatusItem, LanguageStatusSeverity, Memento, Range, Uri, ViewColumn, WebviewView, WebviewViewProvider, commands, env, languages, window } from 'vscode';
import { LanguageClient, StaticFeature } from 'vscode-languageclient/node';
import { installingOn } from './install';
import { rest } from './panel/rest';
import { type Act, type Answer, type Location, INSTALLING, NO_RACK, placeOf } from './panel/view';

/** How long the cursor has to rest before the server is asked. */
const REST = 200;

/** Tells the server that this editor shows the panel, and so wants to know when it may have changed. */
export const showsGoals: StaticFeature = {
	fillClientCapabilities: can => {
		can.experimental = { ...can.experimental as object, rackGoals: true };
	},
	initialize: () => {},
	getState: () => ({ kind: 'static' }),
	clear: () => {},
};

function said(message: string, state = 'noProject'): Answer {
	return { state, message, checking: false, edited: false, function: null, goals: [], nearest: null, moreGoals: 0, log: null, errors: [], advice: '', proofs: [], functions: [] };
}

const OPEN = 'Open a file of a Rattle project to see its goals.';
/** Whether the panel has opened by itself since a rack last served an editor here. */
const OPENED = 'opened';

export class Goals implements WebviewViewProvider, Disposable {
	static readonly view = 'rack.goals';

	private readonly client: () => LanguageClient | undefined;
	private readonly folder: Uri;
	private readonly languages: string[];
	private readonly subscriptions: Disposable[] = [];
	private readonly rested = rest(() => void this.ask(), REST);
	private view: WebviewView | undefined;
	private warning: LanguageStatusItem | undefined;
	private answer = said(OPEN);
	/** Counts the answers, so that a late one is dropped and a button is about the one that is drawn. */
	private asked = 0;
	private serial = 0;
	private drawn: ((text: { drawn: string; elements: string[] }) => void) | undefined;

	/** Without a rack, `install` types what installs it, `howTo` opens the page that says how, and `again` looks for it once more. */
	constructor(extension: Uri, languages: string[], client: () => LanguageClient | undefined, private readonly memory: Memento, private readonly without: { install(): Promise<unknown>; howTo(): Promise<unknown>; again(): Promise<unknown> }) {
		[this.folder, this.languages, this.client] = [Uri.joinPath(extension, 'dist'), languages, client];
		this.subscriptions.push(
			window.registerWebviewViewProvider(Goals.view, this),
			window.onDidChangeTextEditorSelection(e => e.textEditor === window.activeTextEditor && this.rested()),
			window.onDidChangeActiveTextEditor(() => this.rested()),
		);
	}

	/**
	 * Says why no rack serves this editor, with a way to one: in the panel, which opens by itself the first time and leaves the cursor
	 * where it is, and in the status of the languages. A message of VS Code's could not be taken back once a rack is found. `installs`
	 * says that the panel can offer the commands that install it here.
	 */
	async withoutRack(why: string, installs: boolean): Promise<void> {
		this.warn({ ...said(why, NO_RACK), installs });
		if (!this.memory.get(OPENED, false)) {
			await this.memory.update(OPENED, true);
			await commands.executeCommand(`${Goals.view}.focus`, { preserveFocus: true });
		}
	}

	/** Says that the command which installs rack runs in its terminal. */
	installing(): void {
		this.warn(said(installingOn(process.platform), INSTALLING));
	}

	/** Shows an answer without a rack, and says it in the status of the languages too. */
	private warn(answer: Answer): void {
		this.show(answer);
		this.warning ??= languages.createLanguageStatusItem('rack', this.languages);
		this.warning.name = 'Rattle Language Server by RattleRack';
		this.warning.severity = LanguageStatusSeverity.Warning;
		this.warning.text = answer.message;
		this.warning.command = { title: 'Show', command: `${Goals.view}.focus` };
	}

	untrusted(): void {
		this.show(said('Files have colors only until you trust this folder: a check compiles the project, and runs its build script if it has one.'));
	}

	/** Follows the checks of a server that has just started. */
	async follow(client: LanguageClient): Promise<void> {
		this.warning?.dispose();
		this.warning = undefined;
		this.show(said(OPEN));
		this.subscriptions.push(client.onNotification('rack/goalsChanged', () => this.rested()));
		this.rested();
		await this.memory.update(OPENED, undefined);
	}

	resolveWebviewView(view: WebviewView): void {
		this.view = view;
		const { webview } = view;
		webview.options = { enableScripts: true, localResourceRoots: [this.folder] };
		const nonce = randomBytes(16).toString('hex');
		const [script, style] = ['page.js', 'page.css'].map(f => webview.asWebviewUri(Uri.joinPath(this.folder, f)));
		webview.html = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'">
<link rel="stylesheet" href="${style}">
<title>Goals</title>
</head>
<body>
<main>
<p id="status" role="status"></p>
<div id="body"></div>
</main>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
		webview.onDidReceiveMessage(m => void this.told(m));
		view.onDidChangeVisibility(() => view.visible && this.rested());
		view.onDidDispose(() => this.view = undefined);
	}

	/** Asks about the cursor's place, if a panel shows it and the editor in use has a file of rack's. */
	private async ask(): Promise<void> {
		const [client, at] = [this.client(), window.activeTextEditor];
		if (!this.view?.visible || client === undefined || at === undefined || at.document.uri.scheme !== 'file' || !this.languages.includes(at.document.languageId)) {
			return;
		}
		const asked = ++this.asked;
		const params = { textDocument: client.code2ProtocolConverter.asTextDocumentIdentifier(at.document), position: client.code2ProtocolConverter.asPosition(at.selection.active) };
		// A server that ends says so itself.
		const answer = await client.sendRequest<Answer>('rack/goals', params).catch(() => said('rack does not answer.'));
		if (asked === this.asked) {
			this.show(answer);
		}
	}

	private show(answer: Answer, tell = false): void {
		this.answer = answer;
		void this.view?.webview.postMessage({ serial: ++this.serial, answer, tell });
	}

	private async told(m: { ready?: boolean; serial?: number; act?: Act; drawn?: string; elements?: string[] }): Promise<void> {
		if (m.ready) {
			this.show(this.answer);
			this.rested();
		} else if (m.drawn !== undefined) {
			this.drawn?.({ drawn: m.drawn, elements: m.elements ?? [] });
		} else if (m.act !== undefined && m.serial === this.serial) {
			await this.act(m.act).catch((e: Error) => window.showErrorMessage(e.message));
		}
	}

	private async act(act: Act): Promise<void> {
		const a = this.answer;
		switch (act.do) {
			case 'open': {
				const place = placeOf(a, act.list, act.index);
				return place === null ? undefined : this.open(place);
			}
			case 'copy':
				return env.clipboard.writeText(a.goals[act.index]?.start ?? '');
			case 'copyAdvice':
				return env.clipboard.writeText(a.advice);
			case 'install':
				await this.without.install();
				return;
			case 'howTo':
				await this.without.howTo();
				return;
			case 'again':
				await this.without.again();
				return;
			case 'start': {
				const goal = a.goals[act.index];
				if (goal?.canStart && a.function !== null) {
					await this.client()?.sendRequest('workspace/executeCommand', { command: 'rack.startProof', arguments: [{ uri: a.function.location.uri, proof: goal.answer }] });
				}
			}
		}
	}

	private async open(at: Location): Promise<void> {
		const { start } = at.range;
		// The panel is no editor: the file opens in the one that was used last.
		await window.showTextDocument(Uri.parse(at.uri), { viewColumn: window.activeTextEditor?.viewColumn ?? ViewColumn.One, selection: new Range(start.line, start.character, start.line, start.character) });
	}

	/** What the page shows, and presses a button of it: for the tests. */
	readonly test = {
		drawn: () => new Promise<{ drawn: string; elements: string[] }>(told => {
			this.drawn = told;
			this.show(this.answer, true);
		}),
		answer: () => this.answer,
		show: (answer: Answer) => this.show(answer),
		warning: () => this.warning?.text,
		opened: () => this.memory.get(OPENED, false),
		act: (act: Act) => this.act(act),
	};

	dispose(): void {
		this.rested.stop();
		this.warning?.dispose();
		this.subscriptions.forEach(s => s.dispose());
	}
}
