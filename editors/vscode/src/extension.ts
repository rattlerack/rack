// The VS Code side of `rack lsp`: it finds the user's rack and starts it. All that is said of a project is rack's.

import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { access } from 'node:fs/promises';
import { homedir } from 'node:os';
import { delimiter, isAbsolute, join } from 'node:path';
import { promisify } from 'node:util';
import { ExtensionContext, Uri, env, window, workspace } from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';

const INSTALL = 'https://rattlerack.com';
const LANGUAGES = ['rattle', 'antt', 'rack-manifest'];

let client: LanguageClient | undefined;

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

async function start(context: ExtensionContext): Promise<void> {
	const rack = await findRack();
	const why = rack === undefined ? 'rack is not installed, so nothing here is checked.' : await refusal(rack);
	if (rack === undefined || why !== undefined) {
		void ask(context, why ?? '');
		return;
	}
	client = new LanguageClient('rack', 'RattleRack', { command: rack, args: ['lsp'] }, {
		documentSelector: LANGUAGES.map(language => ({ scheme: 'file', language })),
	});
	context.subscriptions.push(client);
	await client.start();
}

async function ask(context: ExtensionContext, why: string): Promise<void> {
	const [install, again] = ['How to Install', 'Try Again'];
	const chosen = await window.showErrorMessage(`RattleRack: ${why}`, install, again);
	if (chosen === install) {
		await env.openExternal(Uri.parse(INSTALL));
		void ask(context, why);
	} else if (chosen === again) {
		await start(context);
	}
}

export async function activate(context: ExtensionContext): Promise<void> {
	// A check compiles the project, so only a trusted folder's is started.
	if (workspace.isTrusted) {
		await start(context);
	} else {
		context.subscriptions.push(workspace.onDidGrantWorkspaceTrust(() => start(context)));
	}
}

export async function deactivate(): Promise<void> {
	await client?.stop();
}
