// Packs the extension into rack.vsix: the same bytes each time from one commit, with the version that version.txt holds.

import { execFileSync } from 'node:child_process';
import { chmodSync, readFileSync } from 'node:fs';
import { createVSIX, listFiles } from '@vscode/vsce';

const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim();
// The archive dates its files, in the local time zone.
process.env.SOURCE_DATE_EPOCH = git('log', '-1', '--format=%ct');
process.env.TZ = 'UTC';
// And it keeps their modes, which are the umask's that the checkout was made with.
for (const file of await listFiles({ dependencies: false })) {
	chmodSync(file, 0o644);
}
await createVSIX({ version: readFileSync('../../version.txt', 'utf8').trim(), updatePackageJson: false, gitTagVersion: false, dependencies: false, packagePath: 'rack.vsix' });
