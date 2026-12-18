export const TYPING_PAUSE_MS = 300;

let lastLocalEdit = -Infinity;

export function noteTyping() {
	lastLocalEdit = performance.now();
}

export function msSinceTyping() {
	return performance.now() - lastLocalEdit;
}

export function isTyping() {
	return msSinceTyping() < TYPING_PAUSE_MS;
}
