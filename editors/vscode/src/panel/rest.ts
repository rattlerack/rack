/** Calls `act` once `ms` have gone by since the last time that this was called. */
export function rest(act: () => void, ms: number): (() => void) & { stop(): void } {
	let timer: ReturnType<typeof setTimeout> | undefined;
	const stop = () => clearTimeout(timer);
	return Object.assign(() => {
		stop();
		timer = setTimeout(act, ms);
	}, { stop });
}
