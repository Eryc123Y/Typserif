/** Whether `source` already imports the names of an `#import "package": names` line. */
export function hasImport(source: string, importLine: string) {
    const wanted = importLine.match(/^#import\s+"([^":]+):[^"]*"\s*:\s*(.+)$/);
    if (!wanted) return source.includes(importLine);
    const [, packageName, names] = wanted;
    const escapedName = packageName.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&');
    const existing = new RegExp(`#import\\s+"${escapedName}:[^"]*"\\s*:\\s*([^\\n]*)`, 'g');
    const imported = [...source.matchAll(existing)].map((match) => match[1]);
    return names.split(',').map((name) => name.trim()).every((name) =>
        imported.some((list) => list.trim().startsWith('*') || list.split(',').some((entry) => entry.trim() === name))
    );
}
