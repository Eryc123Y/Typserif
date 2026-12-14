import { test } from 'node:test';
import assert from 'node:assert/strict';
import { hasImport } from './typst-imports';

const line = '#import "@typserif/utils:0.1.0": drawing';

test('finds the names an import line brings in', () => {
	assert.equal(hasImport(line, line), true);
	assert.equal(hasImport('#import "@typserif/utils:0.2.0": other, drawing', line), true);
	assert.equal(hasImport('#import "@typserif/utils:0.1.0": *', line), true);
});

test('misses imports that do not bring the name in', () => {
	assert.equal(hasImport('', line), false);
	assert.equal(hasImport('#import "@typserif/utils:0.1.0"', line), false);
	assert.equal(hasImport('#import "@typserif/utils:0.1.0": other', line), false);
	assert.equal(hasImport('#import "@typserif/utils:0.1.0": drawing as sketch', line), false);
	assert.equal(hasImport('#import "@someone/utils:0.1.0": drawing', line), false);
});
