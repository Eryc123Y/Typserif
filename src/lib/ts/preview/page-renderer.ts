import { safeSvgElement } from './safe-svg';

export type PageSize = { width: number; height: number };

export type ShownPage = { key: string; raw: string; element: SVGSVGElement | null; size: PageSize | null };

type PreparedPage = { id: number; element: SVGSVGElement | null; size: PageSize | null };

const PX_PER_UNIT: Record<string, number> = { pt: 96 / 72, px: 1, '': 1 };

export function pageSize(svg: string): PageSize | null {
	const root = svg.slice(0, svg.indexOf('>') + 1);
	const width = /\swidth="([\d.]+)(pt|px)?"/.exec(root);
	const height = /\sheight="([\d.]+)(pt|px)?"/.exec(root);
	if (!width || !height) return null;
	const widthPx = parseFloat(width[1]) * PX_PER_UNIT[width[2] ?? ''];
	const heightPx = parseFloat(height[1]) * PX_PER_UNIT[height[2] ?? ''];
	return widthPx > 0 && heightPx > 0 ? { width: widthPx, height: heightPx } : null;
}

export class PageRenderer {
	private prepared = new Map<string, PreparedPage>();
	private nextId = 0;

	hasAll(rawPages: string[]) {
		return rawPages.every((raw) => this.prepared.has(raw));
	}

	prepareSome(rawPages: string[], hasTime: () => boolean) {
		let preparedCount = 0;
		for (const raw of rawPages) {
			if (this.prepared.has(raw)) continue;
			if (preparedCount > 0 && !hasTime()) break;
			this.prepare(raw);
			preparedCount++;
		}
		return preparedCount;
	}

	show(rawPages: string[], isNear: (pageNumber: number) => boolean, previous: ShownPage[]): ShownPage[] {
		const occurrences = new Map<string, number>();
		const shown = rawPages.map((raw, index) => {
			const ready = this.prepared.has(raw) || isNear(index + 1);
			if (!ready && previous[index]) return { ...previous[index], key: previous[index].key.split(':')[0] };
			const page = ready ? this.prepare(raw) : null;
			return { key: page ? String(page.id) : `blank-${index}`, raw, element: page?.element ?? null, size: page?.size ?? pageSize(raw) };
		});
		for (const page of shown) {
			const occurrence = occurrences.get(page.key) ?? 0;
			occurrences.set(page.key, occurrence + 1);
			page.key = `${page.key}:${occurrence}`;
		}
		const kept = new Set([...rawPages, ...shown.map((page) => page.raw)]);
		for (const raw of this.prepared.keys()) if (!kept.has(raw)) this.prepared.delete(raw);
		return shown;
	}

	private prepare(raw: string): PreparedPage {
		let page = this.prepared.get(raw);
		if (!page) {
			page = { id: this.nextId++, element: safeSvgElement(raw), size: pageSize(raw) };
			this.prepared.set(raw, page);
		}
		return page;
	}
}

export function showPage(element: SVGSVGElement | null) {
	return (node: HTMLElement) => {
		if (!element) node.replaceChildren();
		else if (node.firstChild !== element) node.replaceChildren(element.isConnected ? element.cloneNode(true) : element);
	};
}
