// Packs the extension into rack.vsix: the same bytes each time from one commit, with the version that version.txt holds.

import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createVSIX } from '@vscode/vsce';

const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim();
// The archive dates its files, in the local time zone.
process.env.SOURCE_DATE_EPOCH = git('log', '-1', '--format=%ct');
process.env.TZ = 'UTC';
await createVSIX({ version: readFileSync('../../version.txt', 'utf8').trim(), updatePackageJson: false, gitTagVersion: false, dependencies: false, packagePath: 'rack.vsix' });
