// The VS Code side of `rack lsp`: it finds the user's rack and starts it. All that is said of a project is rack's.

import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { access } from 'node:fs/promises';
import { homedir } from 'node:os';
import { delimiter, isAbsolute, join } from 'node:path';
import { promisify } from 'node:util';
import { ExtensionContext, ExtensionMode, Uri, env, window, workspace } from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';
import { Goals, showsGoals } from './goals';

const INSTALL = 'https://rattlerack.com';
const LANGUAGES = ['rattle', 'antt', 'rack-manifest'];

let client: LanguageClient | undefined;
let starting: Promise<void> | undefined;

async function runs(file: string): Promise<boolean> {
	return access(file, constants.X_OK).then(() => true, () => false);
}

/** The rack of the settings, or on PATH, or where `rack setup` puts it: an editor started from a desktop may lack the shell's PATH. */
async function findRack(): Promise<string | undefined> {
	const set = workspace.getConfiguration('rack').get<string>('path', '');
	if (set !== '') {
		return set;
	}
	const data = process.env.XDG_DATA_HOME || join(homedir(), '.local', 'share');
	const folders = (process.env.PATH ?? '').split(delimiter).filter(isAbsolute);
	for (const file of [...folders.map(f => join(f, 'rack')), join(data, 'rattlerack', 'bin', 'rack')]) {
		if (await runs(file)) {
			return file;
		}
	}
	return undefined;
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
function start(context: ExtensionContext, goals: Goals): Promise<void> {
	return starting ??= serve(context, goals).finally(() => starting = undefined);
}

const install = async () => env.openExternal(Uri.parse(INSTALL));

async function serve(context: ExtensionContext, goals: Goals): Promise<void> {
	if (client !== undefined) {
		return;
	}
	const rack = await findRack();
	const why = rack === undefined ? 'rack is not installed, so nothing here is checked.' : await refusal(rack);
	if (rack === undefined || why !== undefined) {
		goals.unserved(why ?? '', true);
		void ask(context, goals, why ?? '');
		return;
	}
	client = new LanguageClient('rack', 'RattleRack', { command: rack, args: ['lsp'] }, {
		documentSelector: LANGUAGES.map(language => ({ scheme: 'file', language })),
	});
	client.registerFeature(showsGoals);
	context.subscriptions.push(client);
	await client.start();
	goals.follow(client);
}

async function ask(context: ExtensionContext, goals: Goals, why: string): Promise<void> {
	const [how, again] = ['How to Install', 'Try Again'];
	const chosen = await window.showErrorMessage(`RattleRack: ${why}`, how, again);
	if (chosen === how) {
		await install();
		void ask(context, goals, why);
	} else if (chosen === again) {
		await start(context, goals);
	}
}

export async function activate(context: ExtensionContext): Promise<unknown> {
	const goals = new Goals(context.extensionUri, ['rattle', 'antt'], () => client, { install, again: () => start(context, goals) });
	context.subscriptions.push(goals);
	// A check compiles the project, so only a trusted folder's is started.
	if (workspace.isTrusted) {
		await start(context, goals);
	} else {
		goals.unserved('Files have colors only until you trust this folder: a check compiles the project.', false);
		context.subscriptions.push(workspace.onDidGrantWorkspaceTrust(() => start(context, goals)));
	}
	return context.extensionMode === ExtensionMode.Test ? goals.test : undefined;
}

export async function deactivate(): Promise<void> {
	await client?.stop();
}
