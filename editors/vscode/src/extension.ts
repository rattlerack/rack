// The VS Code side of `rack lsp`: it finds the user's rack and starts it. All that is said of a project is rack's.

import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { access, readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { delimiter, isAbsolute, join } from 'node:path';
import { promisify } from 'node:util';
import { ExtensionContext, ExtensionMode, Terminal, Uri, env, window, workspace } from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';
import { Goals, showsGoals } from './goals';
import { PAGE, type Way, wayFor } from './install';

/** Where Homebrew puts programs on a Mac with Apple silicon: an editor started from the Dock may lack it on its PATH. */
const HOMEBREW = '/opt/homebrew/bin';
/** How often a rack that is being installed is looked for. */
const LOOK_EVERY = 2_000;
/** How long a shell has to say that it is ready: not every one can. */
const SHELL_WITHIN = 3_000;
const PROMPT_WITHIN = 500;
const MISSING = 'rack is not installed';
const UNCHECKED = 'so nothing here is checked.';
const LANGUAGES = ['rattle', 'antt', 'rack-manifest'];

let client: LanguageClient | undefined;
let starting: Promise<void> | undefined;
let installing: Terminal | undefined;

async function runs(file: string): Promise<boolean> {
	return access(file, constants.X_OK).then(() => true, () => false);
}

/** A program's places on PATH. */
function onPath(name: string): string[] {
	return (process.env.PATH ?? '').split(delimiter).filter(isAbsolute).map(f => join(f, name));
}

async function first(files: string[]): Promise<string | undefined> {
	for (const file of files) {
		if (await runs(file)) {
			return file;
		}
	}
	return undefined;
}

/** The rack of the settings, or on PATH, or where `rack setup` puts it, or Homebrew: an editor started from a desktop may lack the shell's PATH. */
async function findRack(): Promise<string | undefined> {
	const set = workspace.getConfiguration('rack').get<string>('path', '');
	if (set !== '') {
		return set;
	}
	const data = process.env.XDG_DATA_HOME || join(homedir(), '.local', 'share');
	return first([...onPath('rack'), join(data, 'rattlerack', 'bin', 'rack'), ...(process.platform === 'darwin' ? [join(HOMEBREW, 'rack')] : [])]);
}

async function wayHere(): Promise<Way> {
	const brew = await first(onPath('brew')) !== undefined ? '' : await runs(join(HOMEBREW, 'brew')) ? `${HOMEBREW}/` : undefined;
	return wayFor({
		platform: process.platform,
		arch: process.arch,
		release: await readFile('/etc/os-release', 'utf8').catch(() => ''),
		root: process.getuid?.() === 0,
		brew,
	});
}

/** Why this rack cannot serve an editor, or nothing when it can. */
async function refusal(rack: string): Promise<string | undefined> {
	try {
		await promisify(execFile)(rack, ['--json', 'lsp', '--help']);
		return undefined;
	} catch (e) {
		const { code, message } = e as { code?: unknown; message: string };
		// 2 is rack's status for a command that it does not know.
		return code === 2 ? `${rack} is too old to serve an editor: run \`rack self update\`.` : `${rack} does not run: ${message}`;
	}
}

/** Starts the one server, however many ways ask for it. */
function start(context: ExtensionContext, goals: Goals, again = false): Promise<void> {
	return starting ??= serve(context, goals, again).finally(() => starting = undefined);
}

async function howTo(): Promise<void> {
	const way = await wayHere();
	await env.openExternal(Uri.parse('page' in way ? way.page : PAGE));
}

/**
 * Waits until the shell of a terminal reads what is typed, as far as it can say so: what is typed earlier is shown twice. It says that
 * it has started, and draws its prompt a moment after.
 */
async function ready(terminal: Terminal): Promise<void> {
	const started = new Promise<void>(done => {
		const said = window.onDidChangeTerminalShellIntegration(e => e.terminal === terminal && end());
		const late = setTimeout(() => end(), SHELL_WITHIN);
		const end = () => {
			clearTimeout(late);
			said.dispose();
			done();
		};
	});
	await started;
	await new Promise(done => setTimeout(done, PROMPT_WITHIN));
}

/**
 * Types what installs rack into a terminal, where a person reads it and runs it, and serves the editor once rack is there: when the
 * command has ended, since rack is there before its toolchain is, or as soon as it is found, where the shell does not report commands.
 */
async function install(context: ExtensionContext, goals: Goals): Promise<void> {
	const way = await wayHere();
	if (installing !== undefined) {
		installing.show();
		return;
	}
	if ('page' in way) {
		return howTo();
	}
	const terminal = installing = window.createTerminal({ name: 'Install rack', cwd: homedir(), shellPath: way.shell });
	let runs = false;
	const look = async () => {
		if (!runs && client === undefined && await findRack() !== undefined) {
			await start(context, goals);
		}
		if (client !== undefined) {
			clearInterval(looking);
		}
	};
	const looking = setInterval(() => void look(), LOOK_EVERY);
	// A shell that reports its commands gives the line whole, which names rack. One that gives a part of it is as one that reports none.
	const begun = window.onDidStartTerminalShellExecution(e => {
		if (e.terminal === terminal && client === undefined && /\brack\b/.test(e.execution.commandLine.value)) {
			runs = true;
			// A look that is under way says first what it found.
			void Promise.resolve(starting).then(() => runs && goals.installing());
		}
	});
	const over = async (failed: boolean) => {
		runs = false;
		await look();
		if (client === undefined && await findRack() === undefined) {
			await goals.withoutRack(failed ? `${MISSING}: the line in the terminal stopped, and the terminal says why. To run it again, press the up arrow and Enter there.` : `${MISSING}, ${UNCHECKED}`, true);
		}
	};
	const ended = window.onDidEndTerminalShellExecution(e => {
		if (e.terminal === terminal && runs) {
			void over(e.exitCode !== undefined && e.exitCode !== 0);
		}
	});
	const closed = window.onDidCloseTerminal(t => {
		if (t === terminal) {
			installing = undefined;
			clearInterval(looking);
			[begun, ended, closed].forEach(d => d.dispose());
			void (runs ? over(false) : look());
		}
	});
	context.subscriptions.push(begun, ended, closed, { dispose: () => clearInterval(looking) });
	terminal.show();
	await ready(terminal);
	terminal.sendText(way.line, false);
}

async function serve(context: ExtensionContext, goals: Goals, again: boolean): Promise<void> {
	if (client !== undefined) {
		return;
	}
	const rack = await findRack();
	if (rack === undefined) {
		const [missing, way] = [again ? 'rack is still not found on PATH, nor where `rack setup` puts it' : MISSING, await wayHere()];
		await goals.withoutRack(`${missing}, ${UNCHECKED}${'missing' in way ? ` ${way.missing}` : ''}`, 'line' in way);
		return;
	}
	const why = await refusal(rack);
	if (why !== undefined) {
		await goals.withoutRack(why, false);
		return;
	}
	client = new LanguageClient('rack', 'Rattle Language Server by RattleRack', { command: rack, args: ['lsp'] }, {
		documentSelector: LANGUAGES.map(language => ({ scheme: 'file', language })),
	});
	client.registerFeature(showsGoals);
	context.subscriptions.push(client);
	await client.start();
	await goals.follow(client);
}

export async function activate(context: ExtensionContext): Promise<unknown> {
	const goals = new Goals(context.extensionUri, ['rattle', 'antt'], () => client, context.globalState, { install: () => install(context, goals), howTo, again: () => start(context, goals, true) });
	context.subscriptions.push(goals);
	// A check compiles the project and runs its build script with the person's rights, so only a trusted folder's is started.
	if (workspace.isTrusted) {
		await start(context, goals);
	} else {
		goals.untrusted();
		context.subscriptions.push(workspace.onDidGrantWorkspaceTrust(() => start(context, goals)));
	}
	return context.extensionMode === ExtensionMode.Test ? goals.test : undefined;
}

export async function deactivate(): Promise<void> {
	await client?.stop();
}
