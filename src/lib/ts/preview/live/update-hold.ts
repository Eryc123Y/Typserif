import { TYPING_PAUSE_MS, msSinceTyping } from '../../editor/typing-activity';

const MAX_HOLD_MS = 1000;

export class UpdateHold<T> {
	private waiting: T[] = [];
	private heldSince: number | null = null;
	private timer: ReturnType<typeof setTimeout> | undefined;

	constructor(
		private shouldHold: () => boolean,
		private apply: (item: T) => void
	) {}

	add(item: T) {
		this.waiting.push(item);
		if (this.canWait()) this.waitForPause();
		else this.release();
	}

	release() {
		clearTimeout(this.timer);
		this.timer = undefined;
		this.heldSince = null;
		const items = this.waiting;
		this.waiting = [];
		for (const item of items) this.apply(item);
	}

	stop() {
		clearTimeout(this.timer);
		this.waiting = [];
	}

	private heldFor() {
		return this.heldSince === null ? 0 : performance.now() - this.heldSince;
	}

	private canWait() {
		return this.shouldHold() && msSinceTyping() < TYPING_PAUSE_MS && this.heldFor() < MAX_HOLD_MS;
	}

	private waitForPause() {
		this.heldSince ??= performance.now();
		clearTimeout(this.timer);
		const delay = Math.min(TYPING_PAUSE_MS - msSinceTyping(), MAX_HOLD_MS - this.heldFor());
		this.timer = setTimeout(() => (this.canWait() ? this.waitForPause() : this.release()), Math.max(0, delay));
	}
}
