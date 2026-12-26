// Bundles the extension into dist/extension.js, the goal panel's page into dist/page.js and dist/page.css, and the licenses of what is bundled into dist/LICENSES.txt.

import { copyFileSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { build } from 'esbuild';

const { metafile } = await build({ entryPoints: ['src/extension.ts'], bundle: true, platform: 'node', format: 'cjs', external: ['vscode'], minify: true, metafile: true, outfile: 'dist/extension.js' });
// The page has no package in it.
await build({ entryPoints: ['src/panel/page.ts'], bundle: true, platform: 'browser', format: 'iife', packages: 'external', minify: true, outfile: 'dist/page.js' });
copyFileSync('src/panel/page.css', 'dist/page.css');
const packages = new Set(Object.keys(metafile.inputs).map(f => /^(?:.*\/)?node_modules\/(?:@[^/]+\/)?[^/]+/.exec(f)?.[0]).filter(Boolean));
const texts = [...packages].sort().map(folder => {
	const { name, version } = JSON.parse(readFileSync(`${folder}/package.json`, 'utf8'));
	const file = readdirSync(folder).find(f => /^licen[cs]e/i.test(f));
	if (!file) {
		throw new Error(`${name} is bundled and has no license file`);
	}
	return `${name} ${version}\n\n${readFileSync(`${folder}/${file}`, 'utf8').trim()}\n`;
});
writeFileSync('dist/LICENSES.txt', texts.join(`\n${'-'.repeat(80)}\n\n`));
