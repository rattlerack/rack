// How rack is installed on this system: the commands of https://rattlerack.com/install, and which systems they are for.

export const PAGE = 'https://rattlerack.com/install';

/** The page's commands for a Mac, in its order: test/install.test.mjs holds them to docs/how-to/install-rack.md. */
export const MAC = [
	'brew install rattlerack/tap/rack',
	'rack setup',
];

/** The page's commands for Ubuntu and Debian, in its order. */
export const APT = [
	'sudo apt update && sudo apt install -y curl gnupg',
	'curl -fsSL https://release.rattlerack.com/packages/keys/repo-signing-prod.asc | sudo gpg --dearmor -o /usr/share/keyrings/rattlerack.gpg',
	"echo 'deb [signed-by=/usr/share/keyrings/rattlerack.gpg] https://release.rattlerack.com/packages/apt stable main' | sudo tee /etc/apt/sources.list.d/rattlerack.list",
	'sudo apt update && sudo apt install rack',
	'systemctl --user start dbus.socket',
	'rack setup',
];

/** The systems that the page gives the apt commands for, by ID and VERSION_ID of /etc/os-release. */
const WITH_APT = ['ubuntu 24.04', 'debian 12', 'debian 13'];

export interface System {
	/** Node's names of the system and the processor. */
	platform: string;
	arch: string;
	/** The text of /etc/os-release, or nothing where there is none. */
	release: string;
	root: boolean;
	/** What a terminal has to say before `brew`, and before what it installs: nothing where it is on PATH, or else its folder. */
	brew: string | undefined;
}

/**
 * The line that installs rack here, or what is missing for it and the page that says more. `shell` runs the line, which is written for
 * it; without one it means the same in every shell that a Mac's user may have.
 */
export type Way = { line: string; shell?: string } | { missing: string; page: string };

/**
 * What is said while the line runs. Homebrew asks since 7.0.21, until rack is trusted, and again after rack was uninstalled. It
 * takes the one key, without Enter.
 */
export const installingOn = (platform: string) => platform === 'darwin'
	? 'rack is being installed in the terminal. Homebrew may ask there whether to trust and load rattlerack/tap/rack, since it is not one of its own formulas: press y to go on.'
	: 'rack is being installed in the terminal, which may ask you something.';

/** One line: a line break that is typed into a terminal runs what is before it. */
const line = (commands: string[]) => commands.join(' && ');

export function wayFor(system: System): Way {
	if (system.platform === 'darwin') {
		if (system.arch !== 'arm64') {
			return { missing: 'On a Mac, rack needs Apple silicon.', page: PAGE };
		}
		const { brew } = system;
		return brew !== undefined ? { line: line(MAC.map(c => brew + c)) } : { missing: 'On a Mac, Homebrew installs rack, and Homebrew is not installed either.', page: `${PAGE}#install-on-a-mac` };
	}
	const field = (name: string) => new RegExp(`^${name}=(["']?)(.*)\\1$`, 'm').exec(system.release)?.[2];
	if (system.platform === 'linux' && system.arch === 'x64' && WITH_APT.includes(`${field('ID')} ${field('VERSION_ID')}`)) {
		return { line: line(system.root ? APT.map(c => c.replaceAll('sudo ', '')) : APT), shell: '/bin/bash' };
	}
	const name = system.platform === 'linux' && system.arch === 'x64' ? field('PRETTY_NAME') ?? 'this Linux' : 'this system';
	return { missing: `There are no commands here that install rack on ${name}: the install page says what rack needs.`, page: PAGE };
}
